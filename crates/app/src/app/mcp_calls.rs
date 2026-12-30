//! Aufrufe des MCP im UI-Thread ausführen, siehe [`crate::mcp`].

pub(crate) mod capture;
pub(crate) mod spatial;

use std::time::Duration;

use eframe::egui;
use serde_json::{json, Value};

use super::{with_script_context, BetterGeApp};
use crate::mcp::{self, Call, Reply, Server};

/// So viele Zeilen eines Aufrufs stehen im Log.
const LOGGED_LINES: usize = 40;

impl BetterGeApp {
    /// Server nach den Einstellungen starten oder beenden und die Regeln für Skripte übernehmen.
    pub(super) fn apply_script_settings(&mut self, ctx: Option<&egui::Context>) {
        scripting::sandbox::configure(self.config.script_rules());
        let dir = self.mcp_dir.clone().or_else(|| (self.config.mcp && !crate::background::active()).then(mcp::default_dir));
        let (Some(dir), Some(ctx)) = (dir, ctx) else {
            if self.mcp.take().is_some() {
                tracing::info!("{}", t!("MCP server stopped"));
            }
            return;
        };
        if self.mcp.is_some() {
            return;
        }
        let wake = ctx.clone();
        match Server::start(&dir, move || wake.request_repaint()) {
            Ok(s) => {
                self.mcp = Some(s);
                tracing::info!(success = true, "{}", t!("MCP server started: AI programs can run Python code in Better GE"));
            }
            Err(e) => tracing::error!("{}", t!("MCP server not started: {e}")),
        }
    }

    /// Wartende Aufrufe abarbeiten, einmal je Bild.
    pub(super) fn run_mcp(&mut self, ctx: &egui::Context) {
        let ready = self.ui_script_ready();
        let Some(server) = &mut self.mcp else { return };
        if let Some(call) = server.poll_shot(ctx, ready) {
            let reply = if self.load_job.is_some() { Err("Map changed during capture".into()) } else { self.ai_capture(&call.params) };
            let _ = call.reply.send(reply);
            return;
        }
        while let Some(call) = self.mcp.as_mut().and_then(Server::next) {
            if self.load_job.is_some() && call.method != "read_log" {
                let _ = call.reply.send(Err("A map is loading, try again in a few seconds".into()));
                continue;
            }
            if call.method == "screenshot" {
                self.mcp_screenshot(call);
                break;
            }
            let reply = self.mcp_call(&call);
            let _ = call.reply.send(reply);
            ctx.request_repaint();
            // The renderer and pick tree must see edits before the next query.
            if matches!(call.method.as_str(), "run_python" | "undo") {
                break;
            }
        }
    }

    fn mcp_call(&mut self, call: &Call) -> Reply {
        match call.method.as_str() {
            "run_python" => self.mcp_python(&call.params),
            "spatial" => {
                let c = self.ai_camera();
                let o = self.panels.open.as_mut().ok_or("No map open")?;
                spatial::query(o, &c, &call.params)
            }
            "status" => Ok(self.mcp_status()),
            "undo" => {
                let Some(o) = &self.panels.open else { return Err("No map open".into()) };
                if o.map.in_transaction() {
                    return Err("The user is editing right now, try again".into());
                }
                match o.map.undo_label() {
                    Some(scripting::REMOTE_NAME) => {
                        self.undo_redo(true);
                        Ok(json!("Undone"))
                    }
                    Some(other) => Err(format!("The last step is from the user ({}), not undone", i18n::english(other))),
                    None => Err("Nothing to undo".into()),
                }
            }
            "read_log" => {
                let n = call.params["lines"].as_u64().unwrap_or(50).clamp(1, 500) as usize;
                Ok(json!(mcp::shorten(&self.panels.console.logs.try_tail(n).unwrap_or_default().join("\n"))))
            }
            other => Err(format!("Unknown call: {other}")),
        }
    }

    fn mcp_python(&mut self, params: &Value) -> Reply {
        let Some(code) = params["code"].as_str() else { return Err("`code` is missing".into()) };
        let limit = Duration::from_secs(params["timeout"].as_u64().unwrap_or(mcp::TIMEOUT).clamp(1, mcp::MAX_TIMEOUT));
        let console = &mut self.mcp_console;
        let result = with_script_context(self.panels.open.as_mut(), |c| console.run_remote(code, c, limit));
        // Der Nutzer soll nachlesen können, was gelaufen ist.
        let lines = code.lines().count();
        for line in code.lines().take(LOGGED_LINES) {
            tracing::info!("[MCP] {line}");
        }
        if lines > LOGGED_LINES {
            tracing::info!("[MCP] … (+{})", lines - LOGGED_LINES);
        }
        match result {
            Ok(out) => {
                tracing::info!(success = true, "{}", t!("MCP: Python code executed ({lines} line(s))"));
                Ok(json!(if out.lines.is_empty() { "Done, no output".into() } else { mcp::shorten(&out.lines.join("\n")) }))
            }
            Err(e) => {
                tracing::warn!("{}", t!("MCP: Python code failed (undone): {}", e.message.lines().last().unwrap_or_default()));
                Err(mcp::shorten(format!("{}\n{}\nAll changes of this call were undone.", e.lines.join("\n"), e.message).trim_start()))
            }
        }
    }

    fn mcp_status(&self) -> Value {
        let c = &self.panels.viewport.camera;
        let camera = json!([c.position.x, c.position.y, c.position.z, c.yaw.to_degrees(), c.pitch.to_degrees()]);
        let Some(o) = &self.panels.open else { return json!({ "map": null, "camera": camera }) };
        let selected = o.map.selection.nodes();
        json!({
            "version": env!("CARGO_PKG_VERSION"),
            "map": o.map.path().map(|p| p.to_string_lossy().replace('\\', "/")),
            "unsaved": self.is_modified(),
            "terrain": o.terrain.is_some(),
            "selected": selected.iter().take(50).map(|&n| json!({ "node": n.index(), "stableId": o.map.stable_id(n), "name": o.map.name(n), "path": o.map.index_path(n) })).collect::<Vec<_>>(),
            "selectedCount": selected.len(),
            "camera": camera,
            "lastUndoStep": o.map.undo_label().map(i18n::english),
        })
    }

    fn ai_camera(&self) -> crate::camera::EditorCamera {
        self.mcp.as_ref().and_then(|s| s.camera)
            .filter(|(id, _)| self.panels.open.as_ref().is_some_and(|o| o.map.session_id() == *id))
            .map_or(self.panels.viewport.camera, |(_, c)| c)
    }

    fn ai_capture(&mut self, p: &Value) -> Reply {
        let o = self.panels.open.as_ref().ok_or("No map open")?;
        let rs = self.render_state.as_ref().ok_or("No GPU renderer")?;
        let base = if p["fromUser"] == true { self.panels.viewport.camera } else { self.ai_camera() };
        let c = capture::camera(o, base, p)?;
        let time = self.render_ctx.as_ref().map_or(0., |ctx| ctx.input(|i| i.time as f32));
        let reply = capture::capture(rs, o, &c, time, p["ids"] == true)?;
        if let Some(server) = &mut self.mcp {
            server.camera = Some((o.map.session_id(), c));
        }
        Ok(reply)
    }

    fn mcp_screenshot(&mut self, call: Call) {
        if call.params["window"] != true {
            if self.panels.open.is_none() {
                let _ = call.reply.send(Err("No map open".into()));
            } else if let Some(server) = &mut self.mcp {
                server.request_shot(call, false);
            }
        } else if ["camera", "node", "stableId", "ids", "fromUser"].iter().any(|k| call.params.get(*k).is_some_and(|v| v != false)) {
            let _ = call.reply.send(Err("window cannot be combined with AI view options".into()));
        } else if let Some(server) = &mut self.mcp {
            server.request_shot(call, true);
        }
        if let Some(ctx) = &self.render_ctx {
            ctx.request_repaint();
        }
    }
}
