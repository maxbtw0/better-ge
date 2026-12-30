//! Seite „Skripte & MCP“: Schutz der Python-Skripte, freigegebene Ordner und der MCP-Server mit seinen Sicherheitshinweisen.

use super::*;

/// Schalter, die erst nach einer Rückfrage gelten.
#[derive(Clone, Copy, PartialEq)]
pub(super) enum Risk {
    Unprotected,
    Mcp,
}

impl SettingsWindow {
    pub(super) fn scripts_page(&mut self, ui: &mut egui::Ui, theme: &Theme) {
        let d = &mut self.draft;
        card(ui, theme, t!("Python scripts"), |ui| {
            widgets::warning(ui, theme, t!("Python scripts run code on this PC and can change, overwrite and delete files. That can cause data loss. Only run scripts you trust and keep backups of your mods."));
            ui.add_space(6.0);
            let mut on = d.script_protection;
            let description = t!("Scripts and the Python console only write to the mod of the open I3D, the folders of Better GE, the temp folder and the folders below. No other programs, no network, no registry. The base game stays read-only.");
            if toggle_row(ui, theme, &mut on, t!("Protect against harmful scripts"), description).changed() {
                if on {
                    d.script_protection = true;
                } else {
                    self.risk = Some(Risk::Unprotected);
                }
            }
            hint(ui, theme, icons::INFO, t!("This catches mistakes and simple malicious scripts. It is no complete security barrier."));
        });
        card(ui, theme, t!("Allowed folders"), |ui| {
            ui.label(RichText::new(t!("Scripts and the MCP server may also read, change and delete everything in these folders.")).small().color(theme.text_weak.c()));
            ui.add_space(4.0);
            let mut remove = None;
            for (i, folder) in d.script_folders.iter().enumerate() {
                ui.horizontal(|ui| {
                    if ui.button(icons::TRASH).on_hover_text(t!("Remove from the list, the folder itself stays")).clicked() {
                        remove = Some(i);
                    }
                    ui.add(egui::Label::new(folder.display().to_string()).truncate());
                });
            }
            if let Some(i) = remove {
                d.script_folders.remove(i);
            }
            if ui.button(t!("{} Add folder…", icons::FOLDER_PLUS)).clicked() {
                if let Some(p) = crate::file_dialog::FileDialog::new().set_title(t!("Folder for scripts")).pick_folder() {
                    if p.parent().is_some() && !d.script_folders.contains(&p) {
                        d.script_folders.push(p);
                    }
                }
            }
        });
        card(ui, theme, t!("MCP server for AI programs"), |ui| {
            widgets::warning(ui, theme, t!("Through the MCP server an AI program can run Python code in Better GE, change the open I3D and change or delete files in the mod folder and the allowed folders. That can cause data loss. Keep backups and check what the AI wants to run."));
            ui.add_space(6.0);
            let mut on = d.mcp;
            let description = t!("Claude Code, Claude Desktop and other programs with MCP can then work on the open I3D. Every call is one undo step and appears in the log. The protection always applies here, and files outside the mod, the base game and the allowed folders cannot be read either.");
            if toggle_row(ui, theme, &mut on, t!("Turn on MCP server"), description).changed() {
                if on {
                    self.risk = Some(Risk::Mcp);
                } else {
                    d.mcp = false;
                }
            }
            widgets::row_separator(ui, theme);
            row(ui, theme, t!("Set up in Claude Code"), t!("Run this command once in a terminal."), |ui| {
                let command = crate::mcp::claude_code_command();
                let r = ui.button(t!("{} Copy command", icons::COPY)).on_hover_text(&command);
                if r.clicked() {
                    ui.ctx().copy_text(command);
                }
                r
            });
            row(ui, theme, t!("Set up in other programs"), t!("Entry for the MCP configuration, for example `claude_desktop_config.json`."), |ui| {
                let config = crate::mcp::json_config();
                let r = ui.button(t!("{} Copy entry", icons::COPY)).on_hover_text(&config);
                if r.clicked() {
                    ui.ctx().copy_text(config);
                }
                r
            });
            hint(ui, theme, icons::INFO, t!("The connection stays on this PC. Better GE must be running."));
        });
    }

    /// Rückfrage zu [`Risk`]; der Schalter ändert sich erst mit der Bestätigung.
    pub(super) fn show_risk(&mut self, ctx: &egui::Context, theme: &Theme) {
        let Some(risk) = self.risk else { return };
        let (title, text, confirm) = match risk {
            Risk::Unprotected => (
                t!("Turn off protection?"),
                t!("Every script can then start programs, use the network and change or delete all files your Windows account can access. A harmful script could destroy or steal data."),
                t!("Turn off##protection"),
            ),
            Risk::Mcp => (
                t!("Turn on MCP server?"),
                t!("Connected AI programs can then run Python code in Better GE, change the I3D and overwrite or delete files of your mod. Texts in I3Ds or mods from others could mislead the AI. Save a backup first; file changes cannot be undone with Ctrl+Z."),
                t!("Turn on##mcp"),
            ),
        };
        let (choice, close) = crate::dialog::prompt(
            ctx,
            "settings-risk",
            title,
            440.0,
            theme,
            |ui| {
                ui.horizontal_top(|ui| {
                    ui.label(RichText::new(icons::WARNING).size(theme.font_size + 10.0).color(theme.warn.c()));
                    ui.add(egui::Label::new(text).wrap());
                });
            },
            |ui| {
                // Abbrechen hat den Fokus: Enter soll hier nichts einschalten.
                let yes = ui.add(egui::Button::new(confirm).min_size(egui::vec2(crate::panels::widgets::FOOTER_BUTTON, 0.0))).clicked();
                let no = crate::dialog::primary(ui, theme, true, t!("Cancel"));
                if yes { Some(true) } else { no.then_some(false) }
            },
        );
        if choice == Some(true) {
            match risk {
                Risk::Unprotected => self.draft.script_protection = false,
                Risk::Mcp => self.draft.mcp = true,
            }
        }
        if choice.is_some() || close {
            self.risk = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Riskantes gilt erst nach der Bestätigung, das Zurücknehmen sofort.
    #[test]
    fn risky_switches_ask_first() {
        let ctx = egui::Context::default();
        let config = AppConfig::default();
        assert!(config.script_protection && !config.mcp, "sichere Vorgaben");
        config.theme().apply(&ctx);
        for (risk, confirm) in [(Risk::Mcp, "Turn on"), (Risk::Unprotected, "Turn off")] {
            let mut w = SettingsWindow::new(&config);
            w.page = Page::Scripts;
            for label in ["Cancel", confirm] {
                w.risk = Some(risk);
                super::super::tests::click(&ctx, &mut w, label);
                assert!(w.risk.is_none(), "{label}");
                assert_eq!(w.draft.mcp || !w.draft.script_protection, label == confirm, "{label}");
            }
        }
    }
}
