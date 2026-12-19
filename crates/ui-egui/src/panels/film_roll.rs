//! The Film Roll panel: a roll of film whose scans are in the active photo's folder. Convert
//! Negative on top (the whole roll, or one frame on its own), then the roll's notes: importing
//! them and how the scans pair with the frames, what is the same for the whole roll, and the
//! active scan's frame with the phone photo taken when it was shot, and the Zone System for it:
//! the zone map, the zone scale with the scan's share of each zone, each spot reading's zones and
//! what the readings ask for ([`zones`]). Over the scan in the loupe it can show the phone photo
//! and the readings ([`over_scan`]). Everything it changes goes through the `roll.*` and `view.*`
//! commands.

use egui::{Color32, Rect, Sense, Stroke, pos2, vec2};
use lightcraft_catalog::PhotoId;
use lightcraft_catalog::film_roll::{FilmRoll, PairingMode, RollFrame};
use lightcraft_engine::cmd::film_roll::{exposure_text, frame_thumbnail, zones};
use lightcraft_engine::pipeline::visualize::{ZONE_COLORS, zone_of};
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
    // (only a lens changed during the roll: the roll's is under Roll)
    row(ui, "Lens", &f.lens);
    row(ui, "Taken", &f.taken);
    if let Some((la, lo)) = f.gps {
        row(ui, "Position", &format!("{la:.5}, {lo:.5}"));
    }
    let Some(tex) = phone_texture(ui, roll, f.number) else {
        dim(ui, crate::i18n::tr("No phone photo: the frame has none, or the roll file is no longer where it was imported from."));
        zones_section(app, ui, roll, f, id);
        return;
    };
    // the phone photo, with the spot readings and their zones
    padded(ui, |ui| {
        let size = tex.size_vec2();
        let w = ui.available_width().min(size.x);
        let (r, resp) = ui.allocate_exact_size(vec2(w, w * size.y / size.x.max(1.0)), Sense::hover());
        ui.painter().image(tex.id(), r, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);
        let marks: Vec<_> = f.metering.iter().map(|m| ([m.x, m.y], zones::roman(m.zone))).collect();
        paint_marks(ui.painter(), &t, r, &marks);
        describe_photo(ui, resp.id, f);
    });
    padded(ui, |ui| {
        let r = ui.checkbox(&mut app.ui.roll_photo.clone(), crate::i18n::tr("Phone photo over the scan"));
        register(ui, "check:filmRollPhoto", r.rect);
        if r.changed() {
            run(app, ui, "view.rollPhoto", json!({"on": !app.ui.roll_photo}));
        }
    });
    zones_section(app, ui, roll, f, id);
}

/// The phone photo of frame `n`, loaded from the roll file once.
fn phone_texture(ui: &egui::Ui, roll: &FilmRoll, n: i64) -> Option<egui::TextureHandle> {
    let key = egui::Id::unique(format!("film-roll-thumb-{}-{n}", roll.source));
    if let Some(tex) = ui.data(|d| d.get_temp::<Option<egui::TextureHandle>>(key)) {
        return tex;
    }
    let tex = frame_thumbnail(roll, n, THUMB).map(|img| {
        let pixels: Vec<u8> = img.data.iter().flatten().copied().collect();
        let image = egui::ColorImage::from_rgba_unmultiplied([img.width, img.height], &pixels);
        ui.ctx().load_texture(format!("film-roll-{}-{n}", roll.source), image, egui::TextureOptions::LINEAR)
    });
    ui.data_mut(|d| d.insert_temp(key, tex.clone()));
    tex
}

/// Spot readings drawn over `r`: a ring at each (0 … 1 of `r`) with its label beside it.
fn paint_marks(p: &egui::Painter, t: &Tokens, r: Rect, marks: &[([f32; 2], String)]) {
    for ([x, y], label) in marks {
        let c = r.min + vec2(x * r.width(), y * r.height());
        p.circle_stroke(c, 7.0, Stroke::new(2.0, Color32::BLACK));
        p.circle_stroke(c, 7.0, Stroke::new(1.0, Color32::WHITE));
        let at = c + vec2(10.0, -10.0);
        p.text(at + vec2(1.0, 1.0), egui::Align2::LEFT_BOTTOM, label, t.semibold(12.0), Color32::BLACK);
        p.text(at, egui::Align2::LEFT_BOTTOM, label, t.semibold(12.0), Color32::WHITE);
    }
}

/// Names the phone photo for screen readers, with the zones its readings were placed in.
fn describe_photo(ui: &egui::Ui, id: egui::Id, f: &RollFrame) {
    let zones = f.metering.iter().map(|m| zones::roman(m.zone)).collect::<Vec<_>>().join(", ");
    let name = crate::i18n::tr_format!("Phone photo of frame {n}", n = f.number);
    ui.ctx().accesskit_node_builder(id, |node| {
        node.set_role(egui::accesskit::Role::Image);
        node.set_label(name);
        if !zones.is_empty() {
            node.set_value(crate::i18n::tr_format!("Metered zones: {zones}", zones = zones));
        }
    });
}

/// The zone the scan shows at each of the frame's readings (`None`: off the film frame, or the
/// scan not measured yet), read from the scopes' frame of the scan.
fn scan_zones(app: &LightcraftApp, id: PhotoId, f: &RollFrame) -> Vec<Option<f32>> {
    let frame = crate::panels::scopes::frame_srgb(app, id);
    f.metering
        .iter()
        .map(|m| {
            let (_, img, space) = frame.as_ref()?;
            let rgb = lightcraft_raster::scope::color_at(img, zones::on_frame(f, m)?)?;
            Some(zone_of(space.to_srgb8(rgb)))
        })
        .collect()
}

/// How much of the scan is in each zone (fractions), from the scopes' frame (kept per frame).
fn zone_shares(app: &LightcraftApp, ui: &egui::Ui, id: PhotoId) -> Option<[f32; 11]> {
    let (key, img, space) = crate::panels::scopes::frame_srgb(app, id)?;
    let cache = egui::Id::unique(format!("film-roll-zone-shares-{}", id.0));
    if let Some((k, shares)) = ui.data(|d| d.get_temp::<(u64, [f32; 11])>(cache))
        && k == key
    {
        return Some(shares);
    }
    let mut counts = [0u32; 11];
    for px in img.data.iter().filter(|p| p[3] != 0) {
        counts[zone_of(space.to_srgb8([px[0], px[1], px[2]])).round() as usize] += 1;
    }
    let total = counts.iter().sum::<u32>().max(1) as f32;
    let shares = counts.map(|c| c as f32 / total);
    ui.data_mut(|d| d.insert_temp(cache, (key, shares)));
    Some(shares)
}

/// The Zone System for the frame: the view toggles, the zone scale with how much of the scan is
/// in each zone and where the readings were placed, each reading's zones, and what they ask for.
fn zones_section(app: &mut LightcraftApp, ui: &mut egui::Ui, roll: &FilmRoll, f: &RollFrame, id: PhotoId) {
    divider(ui);
    sub_header(ui, "Zones");
    crate::panels::scopes::request_frame_for(app, ui, id);
    let t = Tokens::get(ui.ctx());
    padded(ui, |ui| {
        let r = ui.checkbox(&mut app.ui.show_zones.clone(), crate::i18n::tr("Zone map"));
        register(ui, "check:filmRollZoneMap", r.rect);
        if r.changed() {
            run(app, ui, "view.zoneMap", json!({"on": !app.ui.show_zones}));
        }
        if !f.metering.is_empty() {
            let r = ui.checkbox(&mut app.ui.roll_readings.clone(), crate::i18n::tr("Spot readings on the scan"));
            register(ui, "check:filmRollReadings", r.rect);
            if r.changed() {
                run(app, ui, "view.rollReadings", json!({"on": !app.ui.roll_readings}));
            }
        }
    });
    // the scale: a cell per zone in its map colour, a bar for its share of the scan, a mark under
    // each zone a reading was placed in
    let shares = zone_shares(app, ui, id);
    padded(ui, |ui| {
        let w = ui.available_width();
        let (r, resp) = ui.allocate_exact_size(vec2(w, 74.0), Sense::hover());
        let p = ui.painter();
        let cell = w / 11.0;
        let (bars, scale, marks) = (r.top() + 32.0, r.top() + 34.0, r.top() + 56.0);
        for z in 0..11 {
            let x = r.left() + z as f32 * cell;
            let [cr, cg, cb] = ZONE_COLORS[z];
            if let Some(s) = shares {
                let h = 30.0 * s[z].sqrt();
                p.rect_filled(Rect::from_min_max(pos2(x + 2.0, bars - h), pos2(x + cell - 2.0, bars)), 1.0, t.text_dim);
            }
            let c = Rect::from_min_size(pos2(x, scale), vec2(cell, 20.0));
            p.rect_filled(c, 0.0, Color32::from_rgb(cr, cg, cb));
            let ink = if zone_of([cr, cg, cb]) > 5.5 { Color32::BLACK } else { Color32::WHITE };
            p.text(c.center(), egui::Align2::CENTER_CENTER, zones::roman(z as f32), t.semibold(11.0), ink);
            if f.metering.iter().any(|m| m.zone.round() as usize == z) {
                p.text(pos2(c.center().x, marks), egui::Align2::CENTER_TOP, "\u{25B2}", t.font(11.0), t.text);
            }
        }
        p.rect_stroke(Rect::from_min_size(pos2(r.left(), scale), vec2(w, 20.0)), 0.0, Stroke::new(1.0, t.divider), egui::StrokeKind::Inside);
        let said = shares
            .map(|s| (0..11).filter(|z| s[*z] >= 0.005).map(|z| format!("{} {:.0} %", zones::roman(z as f32), s[z] * 100.0)).collect::<Vec<_>>().join(", "))
            .unwrap_or_default();
        ui.ctx().accesskit_node_builder(resp.id, |node| {
            node.set_role(egui::accesskit::Role::Image);
            node.set_label(crate::i18n::tr("Zone scale"));
            if !said.is_empty() {
                node.set_value(crate::i18n::tr_format!("Share of the scan by zone: {zones}", zones = said));
            }
        });
    });
    if shares.is_none() {
        dim(ui, crate::i18n::tr("The scan's zones show once it is measured."));
    }
    if f.metering.is_empty() {
        dim(ui, crate::i18n::tr("The frame has no spot readings placed in zones."));
        return;
    }
    // each reading: the zone it was placed in, the zone the exposure set put it in, the scan's zone there
    let set = zones::exposure_ev(roll, f);
    let on_scan = scan_zones(app, id, f);
    for (i, (m, scan)) in f.metering.iter().zip(&on_scan).enumerate() {
        let exposed = set.and_then(|ev| zones::zone_at(m, ev)).map(|z| format!("{} ({z:.1})", zones::roman(z))).unwrap_or_else(|| "\u{2013}".into());
        let scan = scan.map(|z| format!("{} ({z:.1})", zones::roman(z))).unwrap_or_else(|| "\u{2013}".into());
        let text = crate::i18n::tr_format!(
            "placed {placed} · exposed {exposed} · on the scan {scan}",
            placed = zones::roman(m.zone),
            exposed = exposed,
            scan = scan
        );
        row(ui, &crate::i18n::tr_format!("Reading {n}", n = i + 1), &text);
    }
    // what the readings ask for, beside what was done
    let Some(plan) = zones::plan(f) else { return };
    let at = f.aperture.map(|n| format!(" ({} at f/{n})", zones::shutter_text(zones::shutter_for(plan.exposure_ev - f.filter_ev.unwrap_or(0.0), n)))).unwrap_or_default();
    row(ui, "Exposure for the shadows", &format!("EV {:.1}{at}", plan.exposure_ev));
    if let Some(ev) = set {
        let off = ev - plan.exposure_ev;
        let said = if off.abs() < 0.17 {
            crate::i18n::tr("as placed").to_owned()
        } else if off < 0.0 {
            crate::i18n::tr_format!("{stops} stops more light than placed", stops = format!("{:.1}", -off))
        } else {
            crate::i18n::tr_format!("{stops} stops less light than placed", stops = format!("{off:.1}"))
        };
        row(ui, "Exposure set", &format!("EV {ev:.1}: {said}"));
    }
    if let Some((m, falls)) = plan.highlight {
        let text = crate::i18n::tr_format!(
            "the highlight placed in {placed} falls in {falls}: {n}",
            placed = zones::roman(m.zone),
            falls = zones::roman(falls),
            n = zones::development_text(plan.development)
        );
        row(ui, "Development", &text);
        if roll.development.zone_development != 0 || plan.development != 0 {
            row(ui, "Roll developed", &zones::development_text(roll.development.zone_development));
        }
    }
}

/// The active scan's roll frame, when its folder keeps a roll and the scan is paired with a frame.
fn paired_frame(app: &LightcraftApp, id: PhotoId) -> Option<(FilmRoll, i64)> {
    let folder = app.session.catalog.photo(id).and_then(|p| lightcraft_catalog::folder_of(p))?;
    let roll = app.session.catalog.folder_roll(&folder)?.clone();
    let n = roll.frame_of(id)?;
    Some((roll, n))
}

/// Over the scan in the loupe (`img`, the photo as drawn, in `visible`, the part of the view it
/// shows in): the frame's spot readings where they fall on it, and the phone photo in the top
/// right corner with a handle at its lower left corner that sizes it (by keyboard: arrows).
pub(crate) fn over_scan(app: &mut LightcraftApp, ui: &mut egui::Ui, id: PhotoId, img: Rect, visible: Rect) {
    if !(app.ui.roll_photo || app.ui.roll_readings) {
        return;
    }
    let Some((roll, n)) = paired_frame(app, id) else { return };
    let Some(f) = roll.frame(n) else { return };
    let t = Tokens::get(ui.ctx());
    let p = ui.painter().with_clip_rect(visible);
    if app.ui.roll_readings && !f.metering.is_empty() {
        crate::panels::scopes::request_frame_for(app, ui, id);
        let on_scan = scan_zones(app, id, f);
        let marks: Vec<_> = f
            .metering
            .iter()
            .zip(&on_scan)
            .filter_map(|(m, scan)| {
                let at = zones::on_frame(f, m)?;
                let placed = zones::roman(m.zone);
                Some((at, scan.map(|z| format!("{placed} \u{2192} {}", zones::roman(z))).unwrap_or(placed)))
            })
            .collect();
        paint_marks(&p, &t, img, &marks);
    }
    if !app.ui.roll_photo {
        return;
    }
    let Some(tex) = phone_texture(ui, &roll, n) else { return };
    let size = tex.size_vec2();
    let w = app.ui.roll_photo_width.min(visible.width() - 2.0 * MARGIN).max(1.0);
    let h = (w * size.y / size.x.max(1.0)).min(visible.height() - 2.0 * MARGIN);
    let w = h * size.x / size.y.max(1.0);
    let r = Rect::from_min_size(pos2(visible.right() - MARGIN - w, visible.top() + MARGIN), vec2(w, h));
    if !r.is_positive() {
        return;
    }
    // (takes the pointer over the photo, so a click on it never lands on the scan)
    let resp = ui.interact(r, egui::Id::unique("film-roll-photo-over-scan"), Sense::click());
    p.rect_filled(r.expand(2.0), 3.0, t.chrome);
    p.image(tex.id(), r, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);
    let marks: Vec<_> = f.metering.iter().map(|m| ([m.x, m.y], zones::roman(m.zone))).collect();
    paint_marks(&p, &t, r, &marks);
    describe_photo(ui, resp.id, f);
    // the handle at the lower left corner: dragged out (left, down) the photo grows
    let handle = Rect::from_center_size(r.left_bottom(), vec2(HANDLE, HANDLE));
    let grip = ui.interact(handle, egui::Id::unique("film-roll-photo-size"), Sense::click_and_drag());
    let mut width = None;
    if grip.dragged() {
        let d = grip.drag_delta();
        width = Some(w - (d.x - d.y * size.x / size.y.max(1.0)) / 2.0);
    }
    if grip.has_focus() {
        let step = ui.input(|i| {
            if i.key_pressed(egui::Key::ArrowLeft) || i.key_pressed(egui::Key::ArrowUp) {
                STEP
            } else if i.key_pressed(egui::Key::ArrowRight) || i.key_pressed(egui::Key::ArrowDown) {
                -STEP
            } else {
                0.0
            }
        });
        if step != 0.0 {
            width = Some(w + step);
        }
    }
    if let Some(width) = width {
        run(app, ui, "view.rollPhoto", json!({"width": width}));
    }
    let lit = grip.hovered() || grip.dragged() || grip.has_focus();
    p.circle_filled(handle.center(), HANDLE / 2.0 - 2.0, if lit { t.accent } else { t.chrome });
    p.circle_stroke(handle.center(), HANDLE / 2.0 - 2.0, Stroke::new(1.5, t.text));
    if grip.has_focus() {
        p.circle_stroke(handle.center(), HANDLE / 2.0 + 1.0, Stroke::new(2.0, t.focus));
    }
    if grip.hovered() || grip.dragged() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeNeSw);
    }
    let width_now = app.ui.roll_photo_width;
    grip.widget_info(|| {
        let mut info = egui::WidgetInfo::labeled(egui::Role::Slider, true, crate::i18n::tr("Phone photo size"));
        info.value = Some(f64::from(width_now));
        info
    });
}

/// Room between the phone photo over the scan and the view's edges.
const MARGIN: f32 = 12.0;
/// The size handle's diameter, and how far an arrow key sizes the photo.
const HANDLE: f32 = 18.0;
const STEP: f32 = 20.0;
