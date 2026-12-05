//! The About view: what fills the main area, over whatever tab or page was showing, after the (i)
//! button at the right end of the tab strip is pressed. Nothing else in the window works until Close
//! (or Enter or Escape) dismisses it, and it is never restored when the app starts again.

use super::*;

/// Where the project lives. The repository address is the one in `Cargo.toml`.
const REPOSITORY: &str = env!("CARGO_PKG_REPOSITORY");
/// GitHub Pages for the repository: the user guide, published from `site/`.
const DOCUMENTATION: &str = "https://steveives.github.io/VT520/";
const DESCRIPTION: &str = "A software emulation of the DEC VT520 terminal: a tabbed desktop application that \
connects over SSH, Telnet, serial ports and local shells, and behaves like a VT520 in VT mode.";
const COPYRIGHT: &str = "\u{a9} 2026 Steve Ives. Released under the BSD 2-Clause License.";
/// The licence, as shipped in the repository's `LICENSE.md`.
const LICENSE: &str = include_str!("../../../../LICENSE.md");
/// Width of the column the text sits in, which the right-justified Close button aligns to.
const WIDTH: f32 = 600.0;
/// Text sizes, in points: the default is too small to read comfortably here.
const BODY_SIZE: f32 = 17.0;
const LICENSE_SIZE: f32 = 14.0;

/// A new issue started from one of the templates in `.github/ISSUE_TEMPLATE`, which set its label and type.
fn new_issue_url(template: &str) -> String {
    format!("{REPOSITORY}/issues/new?template={template}")
}
const BUG_TEMPLATE: &str = "bug_report.yml";
const FEATURE_TEMPLATE: &str = "feature_request.yml";

/// The licence as paragraphs to show: the file's lines are broken for a fixed width, so the lines of
/// each paragraph are joined and the view wraps them to suit itself. The Markdown heading is dropped
/// (the view has its own).
fn license_paragraphs(text: &str) -> Vec<String> {
    text.replace("\r\n", "\n")
        .split("\n\n")
        .map(|p| p.lines().map(str::trim).collect::<Vec<_>>().join(" "))
        .filter(|p| !p.is_empty() && !p.starts_with('#'))
        .collect()
}

impl App {
    /// Draw the About view in `ui` (the main area). Returns when it has been drawn; `self.about` is
    /// cleared if it was dismissed.
    pub(super) fn about_body(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        // Room left for the licence once the rest is drawn, so that Close is still on screen in a small window.
        let available = ui.available_height();
        let license_height = (available - 440.0).clamp(80.0, 260.0);
        // Enter is the default button, Close; Escape is Cancel, which here is the same thing.
        let mut close = dialog::enter_pressed(&ctx) | dialog::escape_pressed(&ctx);
        ui.vertical_centered(|ui| {
            ui.add_space(32.0);
            ui.allocate_ui_with_layout(Vec2::new(WIDTH, available), egui::Layout::top_down(egui::Align::LEFT), |ui| {
                ui.label(egui::RichText::new("VT520").size(40.0).strong());
                ui.label(egui::RichText::new(format!("Version {}", crate::VERSION)).size(BODY_SIZE));
                if !self.renderer.is_empty() {
                    ui.label(egui::RichText::new(format!("Drawn by {}", self.renderer)).size(LICENSE_SIZE).weak());
                }
                ui.add_space(8.0);
                ui.separator();
                ui.add_space(8.0);
                ui.label(egui::RichText::new(DESCRIPTION).size(BODY_SIZE));
                ui.add_space(12.0);
                // Two columns: the places to read, then the places to write to.
                let link = |ui: &mut egui::Ui, text: &str, url: String| {
                    ui.hyperlink_to(egui::RichText::new(text).size(BODY_SIZE), url);
                };
                egui::Grid::new("about-links").num_columns(2).spacing([48.0, 8.0]).show(ui, |ui| {
                    link(ui, "Documentation", DOCUMENTATION.to_string());
                    link(ui, "Request a feature", new_issue_url(FEATURE_TEMPLATE));
                    ui.end_row();
                    link(ui, "GitHub Repository", REPOSITORY.to_string());
                    link(ui, "Report a problem", new_issue_url(BUG_TEMPLATE));
                    ui.end_row();
                });
                ui.add_space(12.0);
                ui.label(egui::RichText::new(COPYRIGHT).size(LICENSE_SIZE).weak());
                ui.add_space(8.0);
                ui.label(egui::RichText::new("License").size(BODY_SIZE).strong());
                egui::Frame::new().fill(ui.visuals().extreme_bg_color).inner_margin(egui::Margin::same(8)).show(ui, |ui| {
                    ui.set_width(WIDTH - 16.0);
                    egui::ScrollArea::vertical().max_height(license_height).auto_shrink([false, true]).show(ui, |ui| {
                        for paragraph in license_paragraphs(LICENSE) {
                            ui.label(egui::RichText::new(paragraph).size(LICENSE_SIZE));
                            ui.add_space(4.0);
                        }
                    });
                });
                ui.add_space(8.0);
                ui.separator();
                dialog::buttons(ui, |ui| {
                    if dialog::default_button(ui, "Close").clicked() {
                        close = true;
                    }
                });
            });
        });
        if close {
            self.about = false;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_issue_links_name_templates_that_exist() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.github/ISSUE_TEMPLATE");
        for template in [BUG_TEMPLATE, FEATURE_TEMPLATE] {
            assert!(dir.join(template).is_file(), "{template}");
            assert!(new_issue_url(template).ends_with(&format!("/issues/new?template={template}")));
        }
    }

    #[test]
    fn the_license_is_shown_as_whole_paragraphs() {
        let paragraphs = license_paragraphs(LICENSE);
        assert!(paragraphs.iter().all(|p| !p.contains('\n') && !p.starts_with('#')));
        assert!(paragraphs.iter().any(|p| p.starts_with("Copyright (c) 2026, Steve Ives")));
        assert!(paragraphs.last().is_some_and(|p| p.ends_with("DAMAGE.")), "the whole text is there");
        assert_eq!(license_paragraphs("# Title\r\n\r\nOne\r\n  two\r\n\r\nThree"), ["One two", "Three"]);
    }
}
