//! Aufrufe des MCP im UI-Thread ausführen, siehe [`crate::mcp`].

mod spatial;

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
        server.poll_shot(ctx, ready);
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
        }
    }

    fn mcp_call(&mut self, call: &Call) -> Reply {
        match call.method.as_str() {
            "run_python" => self.mcp_python(&call.params),
            "spatial" => {
                let o = self.panels.open.as_mut().ok_or("No map open")?;
                spatial::query(o, &self.panels.viewport.camera, &call.params)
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

    fn mcp_screenshot(&mut self, call: Call) {
        if let Some(n) = call.params["node"].as_u64() {
            let bounds = self.panels.open.as_ref().and_then(|o| {
                let id = scene::NodeId::from_index(n as usize);
                o.map.is_node(id).then(|| o.sync.bounds_of(&o.map, &[id]))?
            });
            let Some(b) = bounds else {
                let _ = call.reply.send(Err(format!("{n} is not a node with visible geometry")));
                return;
            };
            self.panels.viewport.camera.focus(b.truncate(), b.w);
        }
        if let Some(list) = call.params["camera"].as_array() {
            let v: Vec<f32> = list.iter().filter_map(|v| v.as_f64()).map(|v| v as f32).collect();
            let Ok(v) = <[f32; 5]>::try_from(v) else {
                let _ = call.reply.send(Err("camera needs 5 numbers: x, y, z, yaw, pitch".into()));
                return;
            };
            self.place_camera(v);
        }
        let window = call.params["window"].as_bool().unwrap_or(false);
        if let Some(server) = &mut self.mcp {
            server.request_shot(call, window);
        }
        if let Some(ctx) = &self.render_ctx {
            ctx.request_repaint();
        }
    }
}
