//! The Film Roll panel: a roll of film whose scans are in the active photo's folder. Convert
//! Negative on top (the whole roll, or one frame on its own), then the roll's notes: importing
//! them and how the scans pair with the frames, what is the same for the whole roll, and the
//! active scan's frame with the phone photo taken when it was shot. Everything it changes goes
//! through the `roll.*` commands.

use egui::{Color32, Sense, vec2};
use lightcraft_catalog::PhotoId;
use lightcraft_catalog::film_roll::{FilmRoll, PairingMode};
use lightcraft_engine::cmd::film_roll::{exposure_text, frame_thumbnail};
use serde_json::{Value, json};

use super::right::header;
use crate::LightcraftApp;
use crate::theme::Tokens;
use crate::widgets::{divider, register, text_button};

/// The longest side of the phone photo shown.
const THUMB: u32 = 640;

fn padded(ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui)) {
    egui::Frame::NONE.inner_margin(egui::Margin { left: 24, right: 22, top: 6, bottom: 6 }).show(ui, add);
}

fn run(app: &mut LightcraftApp, ui: &egui::Ui, command: &str, p: Value) {
    if let Err(e) = app.run(command, p) {
        app.toast_error(ui.ctx(), e);
    }
}

fn sub_header(ui: &mut egui::Ui, title: &str) {
    let t = Tokens::get(ui.ctx());
    padded(ui, |ui| {
        ui.label(egui::RichText::new(crate::i18n::tr(title)).font(t.semibold(13.0)).color(t.text));
    });
}

/// A label and its value on one row (nothing when the value is empty).
fn row(ui: &mut egui::Ui, label: &str, value: &str) {
    if value.trim().is_empty() {
        return;
    }
    let t = Tokens::get(ui.ctx());
    padded(ui, |ui| {
        ui.horizontal_wrapped(|ui| {
            ui.label(egui::RichText::new(crate::i18n::tr(label)).font(t.font(13.0)).color(t.text_dim));
            ui.label(egui::RichText::new(value).font(t.font(13.0)).color(t.text));
        });
    });
}

fn dim(ui: &mut egui::Ui, text: &str) {
    let t = Tokens::get(ui.ctx());
    padded(ui, |ui| {
        ui.label(egui::RichText::new(text).font(t.font(12.0)).color(t.text_dim));
    });
}

pub fn show(app: &mut LightcraftApp, ui: &mut egui::Ui, id: PhotoId) {
    header(ui, "Film Roll");
    // Convert Negative, as Photo ▸ Convert Negative shows it
    super::negative::show(app, ui, id);
    divider(ui);
    let folder = app.session.catalog.photo(id).and_then(|p| lightcraft_catalog::folder_of(p));
    let roll = folder.as_deref().and_then(|f| app.session.catalog.folder_roll(f)).cloned();
    import_section(app, ui, roll.as_ref(), folder.is_some());
    let Some(roll) = roll else { return };
    divider(ui);
    roll_section(ui, &roll);
    divider(ui);
    frame_section(app, ui, &roll, id);
}

fn import_section(app: &mut LightcraftApp, ui: &mut egui::Ui, roll: Option<&FilmRoll>, in_folder: bool) {
    sub_header(ui, "Import");
    let status = match roll {
        None if !in_folder => crate::i18n::tr("This photo is in no folder of the library: import the roll's scans first.").to_string(),
        None => crate::i18n::tr("No roll notes are kept with this folder.").to_string(),
        Some(r) => {
            let file = std::path::Path::new(&r.source).file_name().map(|f| f.to_string_lossy().into_owned()).unwrap_or_default();
            crate::i18n::tr_format!(
                "{file}: {paired} of {frames} frames paired with a scan",
                file = file,
                paired = r.applied.len(),
                frames = r.frames.len()
            )
        }
    };
    dim(ui, &status);
    padded(ui, |ui| {
        ui.horizontal(|ui| {
            let can_pick = in_folder && app.services.pick_roll_data.is_some();
            ui.add_enabled_ui(can_pick, |ui| {
                if text_button(ui, "filmRoll-import", "Import…", false).clicked() {
                    run(app, ui, "roll.importNotes", json!({}));
                }
            });
            if roll.is_some() && text_button(ui, "filmRoll-remove", "Remove Notes", false).clicked() {
                // (one undo step takes it back)
                run(app, ui, "roll.remove", json!({}));
            }
        });
    });
    let Some(roll) = roll else { return };
    let t = Tokens::get(ui.ctx());
    let p = &roll.pairing;
    padded(ui, |ui| {
        ui.horizontal(|ui| {
            ui.label(egui::RichText::new(crate::i18n::tr("Pair by")).font(t.font(13.0)).color(t.text_dim));
            let items = [
                (PairingMode::Automatic, "Automatic", "automatic"),
                (PairingMode::FileNumber, "File Number", "fileNumber"),
                (PairingMode::Order, "Order", "order"),
            ];
            if let Some(mode) = crate::widgets::menu_dropdown(ui, "filmRoll-mode", "Pair by", "", &items, p.mode) {
                run(app, ui, "roll.pair", json!({"mode": mode}));
            }
        });
    });
    if p.mode != PairingMode::FileNumber {
        padded(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(egui::RichText::new(crate::i18n::tr("First frame")).font(t.font(13.0)).color(t.text_dim));
                let labels: Vec<String> = roll.frames.iter().map(|f| f.number.to_string()).collect();
                let mut items: Vec<(Option<i64>, &str, &str)> = vec![(None, crate::i18n::tr("The roll's first"), "first")];
                items.extend(roll.frames.iter().zip(&labels).map(|(f, l)| (Some(f.number), l.as_str(), l.as_str())));
                if let Some(first) = crate::widgets::menu_dropdown(ui, "filmRoll-first", "First frame", "", &items, p.first_frame) {
                    run(app, ui, "roll.pair", json!({"firstFrame": first}));
                }
            });
        });
        padded(ui, |ui| {
            let mut reversed = p.reversed;
            let r = ui.checkbox(&mut reversed, crate::i18n::tr("Scanned from the roll's end"));
            register(ui, "check:filmRollReversed", r.rect);
            if r.changed() {
                run(app, ui, "roll.pair", json!({"reversed": reversed}));
            }
        });
    }
    padded(ui, |ui| {
        let mut measured = p.measured_shutter;
        let available = !roll.shutter_measurements.is_empty();
        ui.add_enabled_ui(available, |ui| {
            let r = ui.checkbox(&mut measured, crate::i18n::tr("Measured shutter speeds"));
            register(ui, "check:filmRollMeasured", r.rect);
            if r.changed() {
                run(app, ui, "roll.pair", json!({"measuredShutter": measured}));
            }
        });
    });
    padded(ui, |ui| {
        if text_button(ui, "filmRoll-develop", "Develop Roll Like This Frame", false).clicked() {
            run(app, ui, "roll.develop", json!({}));
        }
    });
}

fn roll_section(ui: &mut egui::Ui, roll: &FilmRoll) {
    sub_header(ui, "Roll");
    let name = match roll.number {
        Some(n) if !roll.name.contains(&n.to_string()) => format!("{} ({n})", roll.name),
        _ => roll.name.clone(),
    };
    row(ui, "Name", &name);
    row(ui, "Camera", &roll.camera);
    let mut lens = roll.lens.clone();
    if let Some(f) = roll.focal_mm {
        lens.push_str(&format!(" · {f} mm"));
    }
    if let Some(a) = roll.max_aperture {
        lens.push_str(&format!(" · f/{a}"));
    }
    row(ui, "Lens", lens.trim_start_matches(" · "));
    let kind = match roll.film.kind.as_str() {
        "bw" => crate::i18n::tr("black-and-white negative"),
        "color" => crate::i18n::tr("colour negative"),
        "slide" => crate::i18n::tr("slide"),
        _ => "",
    };
    let film = [roll.film.brand.as_str(), roll.film.name.as_str()].iter().filter(|s| !s.is_empty()).copied().collect::<Vec<_>>().join(" ");
    let iso = roll.film.iso.map(|i| format!("ISO {i}")).unwrap_or_default();
    row(ui, "Film", &[film, iso, kind.to_string(), roll.format.clone()].iter().filter(|s| !s.is_empty()).cloned().collect::<Vec<_>>().join(" · "));
    let d = &roll.development;
    let mut dev = vec![d.developer.clone(), d.dilution.clone()];
    if let Some(s) = d.seconds {
        dev.push(format!("{}:{:02} min", s / 60, s % 60));
    }
    if let Some(c) = d.temperature_c {
        dev.push(format!("{c} °C"));
    }
    if d.push_pull != 0 {
        dev.push(format!("{:+}", d.push_pull));
    }
    row(ui, "Development", &dev.into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" · "));
    row(ui, "Keywords", &roll.keywords.join(", "));
}

fn frame_section(app: &mut LightcraftApp, ui: &mut egui::Ui, roll: &FilmRoll, id: PhotoId) {
    sub_header(ui, "Frame");
    let t = Tokens::get(ui.ctx());
    let current = roll.frame_of(id);
    padded(ui, |ui| {
        ui.horizontal(|ui| {
            ui.label(egui::RichText::new(crate::i18n::tr("This scan is frame")).font(t.font(13.0)).color(t.text_dim));
            let labels: Vec<String> = roll.frames.iter().map(|f| f.number.to_string()).collect();
            let mut items: Vec<(Option<i64>, &str, &str)> = vec![(None, crate::i18n::tr("None"), "none")];
            items.extend(roll.frames.iter().zip(&labels).map(|(f, l)| (Some(f.number), l.as_str(), l.as_str())));
            if let Some(frame) = crate::widgets::menu_dropdown(ui, "filmRoll-frame", "This scan is frame", "", &items, current) {
                run(app, ui, "roll.assign", json!({"id": id.0, "frame": frame}));
            }
        });
    });
    let Some(f) = current.and_then(|n| roll.frame(n)) else {
        dim(ui, crate::i18n::tr("This scan is paired with no frame of the roll."));
        return;
    };
    row(ui, "Exposure", &exposure_text(roll, f));
    row(ui, "Taken", &f.taken);
    if let Some((la, lo)) = f.gps {
        row(ui, "Position", &format!("{la:.5}, {lo:.5}"));
    }
    // the phone photo, with the spot readings and their zones
    let key = egui::Id::unique(format!("film-roll-thumb-{}-{}", roll.source, f.number));
    let tex = match ui.data(|d| d.get_temp::<Option<egui::TextureHandle>>(key)) {
        Some(tex) => tex,
        None => {
            let tex = frame_thumbnail(roll, f.number, THUMB).map(|img| {
                let pixels: Vec<u8> = img.data.iter().flatten().copied().collect();
                let image = egui::ColorImage::from_rgba_unmultiplied([img.width, img.height], &pixels);
                ui.ctx().load_texture(format!("film-roll-{}-{}", roll.source, f.number), image, egui::TextureOptions::LINEAR)
            });
            ui.data_mut(|d| d.insert_temp(key, tex.clone()));
            tex
        }
    };
    let Some(tex) = tex else {
        dim(ui, crate::i18n::tr("No phone photo: the frame has none, or the roll file is no longer where it was imported from."));
        return;
    };
    padded(ui, |ui| {
        let size = tex.size_vec2();
        let w = ui.available_width().min(size.x);
        let (r, resp) = ui.allocate_exact_size(vec2(w, w * size.y / size.x.max(1.0)), Sense::hover());
        ui.painter().image(tex.id(), r, egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)), Color32::WHITE);
        for m in &f.metering {
            let c = r.min + vec2(m.x * r.width(), m.y * r.height());
            ui.painter().circle_stroke(c, 7.0, egui::Stroke::new(2.0, Color32::BLACK));
            ui.painter().circle_stroke(c, 7.0, egui::Stroke::new(1.0, Color32::WHITE));
            let zone = roman(m.zone);
            let at = c + vec2(10.0, -10.0);
            ui.painter().text(at + vec2(1.0, 1.0), egui::Align2::LEFT_BOTTOM, &zone, t.semibold(12.0), Color32::BLACK);
            ui.painter().text(at, egui::Align2::LEFT_BOTTOM, &zone, t.semibold(12.0), Color32::WHITE);
        }
        let zones = f.metering.iter().map(|m| roman(m.zone)).collect::<Vec<_>>().join(", ");
        let name = crate::i18n::tr_format!("Phone photo of frame {n}", n = f.number);
        ui.ctx().accesskit_node_builder(resp.id, |node| {
            node.set_role(egui::accesskit::Role::Image);
            node.set_label(name);
            if !zones.is_empty() {
                node.set_value(crate::i18n::tr_format!("Metered zones: {zones}", zones = zones));
            }
        });
    });
}

/// A zone as the zone system writes it (5 → `V`); a fraction as a number.
fn roman(zone: f32) -> String {
    const R: [&str; 11] = ["0", "I", "II", "III", "IV", "V", "VI", "VII", "VIII", "IX", "X"];
    if zone.fract() == 0.0 && (0.0..=10.0).contains(&zone) { R[zone as usize].to_string() } else { format!("{zone:.1}") }
}
