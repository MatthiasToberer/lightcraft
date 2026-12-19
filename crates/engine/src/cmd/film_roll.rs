//! Film rolls: a roll's shooting notes (an NFR file, https://github.com/MatthiasToberer/nfr-format, or a
//! `.negativicer` roll package: a ZIP holding `roll.json`
//! and a phone photo per frame, or that JSON on its own) kept with the folder of the roll's scans
//! ([`lightcraft_catalog::film_roll`]). Each scan is paired with a frame, by the number its file
//! name ends in or by file-name order, or by hand, and takes the frame's camera, lens, exposure,
//! time and position in place of what the scanning camera wrote. What the notes set is remembered
//! per scan, so pairing again or taking the notes off changes only those values and keeps what
//! the user typed. Importing also turns Convert Negative on with the film's preset, every frame
//! converting with one measurement of the first scan, as a lab converts a roll.

use std::collections::{BTreeMap, HashSet};

use lightcraft_catalog::film_roll::{Applied, Development, FilmRoll, MeteringPoint, Pairing, PairingMode, RollFilm, RollFrame};
use lightcraft_catalog::{Meta, Op, PhotoId};
use serde::Deserialize;
use serde_json::{Value, json};

pub mod zones;

use super::{CommandSpec, always, bad, bool_or, cmd, has_active, str_param};
use crate::{Result, Session};

/// The largest roll file read (a roll's phone photos are a few MB).
const MAX_FILE: u64 = 64 << 20;

/// The largest phone photo read from a roll file.
const MAX_IMAGE: u64 = 16 << 20;

/// The `format` a roll file states.
const FORMAT: &str = "negativicer-roll";

// ---- reading a roll file ----

#[derive(Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
struct FileRoot {
    format: String,
    camera: Option<FileCamera>,
    lens: Option<FileLens>,
    film: Option<FileFilm>,
    frame_images: BTreeMap<String, String>,
    roll: FileRoll,
}

#[derive(Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
struct FileCamera {
    name: String,
    capture_format: String,
    shutter_measurements: Vec<FileShutter>,
}

#[derive(Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
struct FileShutter {
    nominal_seconds: Option<f64>,
    samples: Vec<f64>,
}

#[derive(Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
struct FileLens {
    name: String,
    #[serde(rename = "focalLengthMM")]
    focal_length_mm: Option<f32>,
    min_aperture: Option<f32>,
    max_aperture: Option<f32>,
}

#[derive(Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
struct FileFilm {
    brand: String,
    name: String,
    #[serde(rename = "boxISO")]
    box_iso: Option<u32>,
    stock_type: String,
}

#[derive(Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
struct FileRoll {
    roll_number: Option<u32>,
    exposures: Vec<FileExposure>,
    film_name_snapshot: Option<String>,
    keywords: Option<String>,
    development: Option<FileDevelopment>,
}

#[derive(Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
struct FileDevelopment {
    developer: String,
    dilution: String,
    minutes: Option<f64>,
    temperature_c: Option<f32>,
    push_pull: Option<f64>,
}

#[derive(Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
struct FileExposure {
    frame_number: i64,
    timestamp: String,
    aperture_label: String,
    shutter_seconds: Option<f64>,
    iso: Option<u32>,
    #[serde(rename = "compensationEV")]
    compensation_ev: Option<f64>,
    gps_latitude: Option<f64>,
    gps_longitude: Option<f64>,
    metering_points: Vec<FileMetering>,
    lens_name: String,
}

#[derive(Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
struct FileMetering {
    #[serde(rename = "evAtISO")]
    ev_at_iso: Option<f32>,
    zone: Option<f32>,
    x: Option<f32>,
    y: Option<f32>,
}

/// The roll file's `roll.json` in `bytes`, and the folder it is in inside a ZIP package: an NFR
/// file or a `.negativicer` package (its `roll.json` at the top or in the package's folder), or
/// the JSON itself.
fn read_package(bytes: &[u8]) -> std::result::Result<(Vec<u8>, String), String> {
    Ok(if bytes.starts_with(b"PK") {
        let limits = craft_zip::Limits { max_entries: 10_000, max_total_bytes: MAX_FILE };
        let mut zip = craft_zip::Archive::open(bytes, limits).map_err(|e| format!("not a readable roll file: {e}"))?;
        let name = zip
            .names()
            .find(|n| n.as_ref() == "roll.json" || n.ends_with("/roll.json"))
            .map(|n| n.into_owned())
            .ok_or("the roll file has no roll.json")?;
        let folder = name.strip_suffix("roll.json").unwrap_or("").trim_end_matches('/').to_string();
        (zip.read(&name, MAX_FILE).map_err(|e| e.to_string())?.ok_or("the roll file has no roll.json")?, folder)
    } else {
        (bytes.to_vec(), String::new())
    })
}

/// A `.negativicer` roll's notes.
fn read_file(json: &[u8]) -> std::result::Result<FileRoot, String> {
    let root: FileRoot = serde_json::from_slice(json).map_err(|e| format!("not roll notes: {e}"))?;
    if root.format != FORMAT {
        return Err(format!("not roll notes (format `{}`, expected `{NFR_FORMAT}` or `{FORMAT}`)", root.format));
    }
    Ok(root)
}

// ---- reading an NFR file (Negative Film Roll 1.x, https://github.com/MatthiasToberer/nfr-format) ----

/// The `format` an NFR file states.
const NFR_FORMAT: &str = "nfr";

/// The NFR major version read; every 1.x file is.
const NFR_MAJOR: &str = "1";

#[derive(Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
struct FormatOnly {
    format: String,
}

#[derive(Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
struct NfrRoot {
    spec_version: String,
    generator: NfrGenerator,
    roll: NfrRoll,
    camera: Option<NfrCamera>,
    lenses: Vec<NfrLens>,
    filters: Vec<NfrFilter>,
    film: Option<NfrFilm>,
    development: Option<NfrDevelopment>,
    frames: Vec<NfrFrame>,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct NfrGenerator {
    name: String,
}

#[derive(Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
struct NfrRoll {
    number: Option<u32>,
    title: Option<String>,
    keywords: Vec<String>,
}

#[derive(Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
struct NfrCamera {
    name: String,
    format: String,
    shutter_measurements: Vec<NfrShutter>,
}

#[derive(Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
struct NfrShutter {
    nominal_seconds: Option<f64>,
    measured_seconds: Vec<f64>,
}

#[derive(Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
struct NfrLens {
    id: String,
    name: String,
    #[serde(rename = "focalLengthMM")]
    focal_length_mm: Option<f32>,
    max_aperture: Option<f32>,
    shutter_measurements: Vec<NfrShutter>,
}

#[derive(Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
struct NfrFilter {
    id: String,
    #[serde(rename = "factorEV")]
    factor_ev: Option<f64>,
}

#[derive(Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
struct NfrFilm {
    brand: String,
    name: String,
    #[serde(rename = "type")]
    kind: String,
    #[serde(rename = "boxISO")]
    box_iso: Option<f64>,
}

#[derive(Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
struct NfrDevelopment {
    developer: String,
    dilution: String,
    push_pull_stops: Option<f64>,
    zone_development: Option<f64>,
    time_minutes: Option<f64>,
    temperature_c: Option<f32>,
}

#[derive(Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
struct NfrFrame {
    number: i64,
    taken_at: String,
    blank: bool,
    lens_id: Option<String>,
    aperture: Option<f32>,
    shutter_seconds: Option<f64>,
    iso: Option<f64>,
    #[serde(rename = "exposureCompensationEV")]
    exposure_compensation_ev: Option<f64>,
    filter_ids: Vec<String>,
    metering: Option<NfrMetering>,
    location: Option<NfrLocation>,
    image: String,
    image_frame: Option<NfrImageFrame>,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct NfrImageFrame {
    x: f32,
    y: f32,
    width: f32,
    height: f32,
}

#[derive(Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
struct NfrMetering {
    points: Vec<NfrPoint>,
}

#[derive(Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
struct NfrPoint {
    ev100: Option<f32>,
    zone: Option<f32>,
    x: Option<f32>,
    y: Option<f32>,
}

#[derive(Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
struct NfrLocation {
    latitude: Option<f64>,
    longitude: Option<f64>,
}

/// An NFR `camera.format` as the roll's format.
fn nfr_format(format: &str) -> &'static str {
    let f = format.to_ascii_lowercase();
    if f.starts_with("135") {
        "35mm"
    } else if f.starts_with("120") || f.starts_with("220") {
        "120"
    } else {
        match f.as_str() {
            "sheet-4x5" => "4x5",
            "sheet-8x10" => "8x10",
            _ => "",
        }
    }
}

/// An NFR `film.type` as the roll film's kind.
fn nfr_kind(kind: &str) -> &'static str {
    match kind {
        "bwNegative" => "bw",
        "colorNegative" => "color",
        "colorSlide" | "bwSlide" => "slide",
        _ => "",
    }
}

/// (nominal, measured mean) for each measurement with a speed and readings.
fn nfr_shutters(m: &[NfrShutter]) -> Vec<(f64, f64)> {
    m.iter()
        .filter_map(|m| {
            let nominal = m.nominal_seconds.filter(|n| n.is_finite() && *n > 0.0)?;
            let samples: Vec<f64> = m.measured_seconds.iter().copied().filter(|s| s.is_finite() && *s > 0.0).collect();
            (!samples.is_empty()).then(|| (nominal, samples.iter().sum::<f64>() / samples.len() as f64))
        })
        .collect()
}

fn positive_iso(iso: Option<f64>) -> Option<u32> {
    iso.filter(|i| i.is_finite() && *i >= 1.0 && *i <= f64::from(u32::MAX)).map(|i| i.round() as u32)
}

/// The roll in an NFR file's `roll.json`, from `folder` of the package read from `path`.
fn nfr_roll_from(json: &[u8], folder: &str, path: &str) -> std::result::Result<FilmRoll, String> {
    let root: NfrRoot = serde_json::from_slice(json).map_err(|e| format!("not an NFR roll: {e}"))?;
    let major = root.spec_version.split('.').next().unwrap_or("").trim();
    if major != NFR_MAJOR {
        return Err(format!("NFR version `{}` is not supported (this version reads NFR 1.x)", root.spec_version));
    }
    // NFR 1.1 counts compensation as on a camera's dial (+ = more light); Negativicer wrote 1.0 the other way round
    let comp_sign = if root.spec_version.trim() == "1.0" && root.generator.name == "Negativicer" { -1.0 } else { 1.0 };
    let camera = root.camera.unwrap_or_default();
    let film = root.film.unwrap_or_default();
    let dev = root.development.unwrap_or_default();
    // the roll's lens: the one most frames name, else the only one
    let mut uses: BTreeMap<&str, usize> = BTreeMap::new();
    for f in root.frames.iter().filter(|f| !f.blank) {
        if let Some(id) = f.lens_id.as_deref() {
            *uses.entry(id).or_default() += 1;
        }
    }
    let lens = match uses.iter().max_by_key(|(_, n)| **n) {
        Some((id, _)) => root.lenses.iter().find(|l| l.id == *id),
        None if root.lenses.len() == 1 => root.lenses.first(),
        None => None,
    };
    let (developer, split) = split_dilution(&dev.developer);
    let title = root.roll.title.as_deref().map(str::trim).unwrap_or("");
    let name = if !title.is_empty() {
        title.to_string()
    } else if !folder.is_empty() {
        folder.rsplit('/').next().unwrap_or(folder).to_string()
    } else {
        std::path::Path::new(path).file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default()
    };
    let roll_iso = positive_iso(film.box_iso);
    let mut frames: Vec<RollFrame> = root
        .frames
        .into_iter()
        .filter(|f| !f.blank && f.number > 0)
        .map(|f| {
            let iso = positive_iso(f.iso);
            // NFR readings are at ISO 100; the roll keeps them at the frame's ISO
            let shift = iso.or(roll_iso).map(|i| (f64::from(i) / 100.0).log2() as f32).unwrap_or(0.0);
            let location = f.location.unwrap_or_default();
            // a lens changed during the roll: the frame's own, when it isn't the roll's
            let own = f.lens_id.as_deref().and_then(|id| root.lenses.iter().find(|l| l.id == id)).filter(|l| lens.is_none_or(|r| r.id != l.id));
            RollFrame {
                number: f.number,
                taken: f.taken_at,
                aperture: f.aperture.filter(|a| a.is_finite() && *a > 0.0),
                shutter_seconds: f.shutter_seconds.filter(|t| t.is_finite() && *t > 0.0),
                iso,
                compensation_ev: f.exposure_compensation_ev.filter(|c| c.is_finite()).map(|c| (comp_sign * c) as f32),
                // the filters on the lens: their factors add up
                filter_ev: {
                    let factors: Vec<f64> = f
                        .filter_ids
                        .iter()
                        .filter_map(|id| root.filters.iter().find(|x| x.id == *id)?.factor_ev.filter(|e| e.is_finite()))
                        .collect();
                    (!factors.is_empty()).then(|| factors.iter().sum::<f64>() as f32)
                },
                gps: match (location.latitude, location.longitude) {
                    (Some(la), Some(lo)) if la.abs() <= 90.0 && lo.abs() <= 180.0 => Some((la, lo)),
                    _ => None,
                },
                // spot readings only: a reading with no place on the picture or no zone is the scene's
                metering: f
                    .metering
                    .unwrap_or_default()
                    .points
                    .iter()
                    .filter_map(|m| Some(MeteringPoint { x: m.x?, y: m.y?, zone: m.zone?, ev: m.ev100.map(|e| e + shift).unwrap_or(f32::NAN) }))
                    .filter(|m| (0.0..=1.0).contains(&m.x) && (0.0..=1.0).contains(&m.y) && m.zone.is_finite())
                    .collect(),
                image: match f.image.trim_start_matches('/') {
                    "" => String::new(),
                    p if folder.is_empty() => p.to_string(),
                    p => format!("{folder}/{p}"),
                },
                lens: own.map(|l| l.name.trim().to_string()).unwrap_or_default(),
                focal_mm: own.and_then(|l| l.focal_length_mm).filter(|f| f.is_finite() && *f > 0.0),
                image_frame: f
                    .image_frame
                    .map(|r| [r.x, r.y, r.width, r.height])
                    .filter(|r| r.iter().all(|v| v.is_finite()) && r[2] > 0.0 && r[3] > 0.0),
            }
        })
        .collect();
    frames.sort_by_key(|f| f.number);
    frames.dedup_by_key(|f| f.number);
    let mut shutter_measurements = nfr_shutters(&camera.shutter_measurements);
    shutter_measurements.extend(lens.map(|l| nfr_shutters(&l.shutter_measurements)).unwrap_or_default());
    Ok(FilmRoll {
        source: path.to_string(),
        name,
        number: root.roll.number,
        camera: camera.name.trim().to_string(),
        format: nfr_format(&camera.format).to_string(),
        lens: lens.map(|l| l.name.trim().to_string()).unwrap_or_default(),
        focal_mm: lens.and_then(|l| l.focal_length_mm).filter(|f| f.is_finite() && *f > 0.0),
        max_aperture: lens.and_then(|l| l.max_aperture).filter(|a| a.is_finite() && *a > 0.0),
        film: RollFilm {
            brand: film.brand.trim().to_string(),
            name: film.name.trim().to_string(),
            iso: roll_iso,
            kind: nfr_kind(&film.kind).to_string(),
        },
        development: Development {
            developer,
            dilution: if dev.dilution.trim().is_empty() { split } else { dev.dilution.trim().replace(':', "+") },
            seconds: dev.time_minutes.filter(|m| m.is_finite() && *m > 0.0).map(|m| (m * 60.0).round() as u32),
            temperature_c: dev.temperature_c.filter(|t| t.is_finite()),
            push_pull: dev.push_pull_stops.filter(|p| p.is_finite()).map(|p| p.round().clamp(-3.0, 3.0) as i8).unwrap_or(0),
            zone_development: dev.zone_development.filter(|n| n.is_finite()).map(|n| n.round().clamp(-3.0, 3.0) as i8).unwrap_or(0),
        },
        keywords: root.roll.keywords.iter().map(|k| k.trim()).filter(|k| !k.is_empty()).map(str::to_string).collect(),
        frames,
        shutter_measurements,
        pairing: Pairing::default(),
        applied: Vec::new(),
    })
}

/// A developer name with its dilution split off: `Rodinal 1:25`, `Rodinal (1+25)` → (`Rodinal`,
/// `1+25`); `D-76 stock` → (`D-76`, `stock`).
fn split_dilution(name: &str) -> (String, String) {
    let name = name.trim();
    let Some((head, last)) = name.rsplit_once(' ') else { return (name.to_string(), String::new()) };
    if last.eq_ignore_ascii_case("stock") {
        return (head.trim().to_string(), "stock".into());
    }
    let inner = last.strip_prefix('(').and_then(|l| l.strip_suffix(')')).unwrap_or(last);
    let mut parts = inner.split([':', '+']);
    match (parts.next(), parts.next(), parts.next()) {
        (Some(a), Some(b), None)
            if !a.is_empty() && !b.is_empty() && a.bytes().all(|c| c.is_ascii_digit()) && b.bytes().all(|c| c.is_ascii_digit()) =>
        {
            (head.trim().to_string(), format!("{a}+{b}"))
        }
        _ => (name.to_string(), String::new()),
    }
}

fn film_format(capture: &str) -> &'static str {
    let c = capture.to_ascii_lowercase();
    if c.starts_with("35mm") || c.starts_with("135") {
        "35mm"
    } else if c.starts_with("120") {
        "120"
    } else if c.starts_with("4x5") {
        "4x5"
    } else if c.starts_with("8x10") {
        "8x10"
    } else {
        ""
    }
}

fn film_kind(stock: &str) -> &'static str {
    match stock.to_ascii_lowercase().as_str() {
        "" => "",
        "bw" | "b&w" | "blackandwhite" | "monochrome" => "bw",
        "slide" | "reversal" | "e6" | "positive" => "slide",
        _ => "color",
    }
}

/// The roll in `bytes`, read from `path` (its pairing, and what it was applied to, empty).
fn roll_from(bytes: &[u8], path: &str) -> std::result::Result<FilmRoll, String> {
    let (json, folder) = read_package(bytes)?;
    let format: FormatOnly = serde_json::from_slice(&json).map_err(|e| format!("not roll notes: {e}"))?;
    if format.format == NFR_FORMAT {
        return nfr_roll_from(&json, &folder, path);
    }
    let root = read_file(&json)?;
    let camera = root.camera.unwrap_or_default();
    let lens = root.lens.unwrap_or_default();
    let film = root.film.unwrap_or_default();
    let dev = root.roll.development.unwrap_or_default();
    let (developer, split) = split_dilution(&dev.developer);
    let name = if !folder.is_empty() {
        folder.rsplit('/').next().unwrap_or(&folder).to_string()
    } else {
        std::path::Path::new(path).file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default()
    };
    let film_name = film.name.trim().to_string();
    let snapshot = root.roll.film_name_snapshot.unwrap_or_default();
    let mut frames: Vec<RollFrame> = root
        .roll
        .exposures
        .into_iter()
        .map(|e| {
            let image =
                root.frame_images.get(&e.frame_number.to_string()).map(|p| if folder.is_empty() { p.clone() } else { format!("{folder}/{p}") });
            RollFrame {
                number: e.frame_number,
                taken: e.timestamp,
                aperture: e.aperture_label.trim().trim_start_matches("f/").parse::<f32>().ok().filter(|a| a.is_finite() && *a > 0.0),
                shutter_seconds: e.shutter_seconds.filter(|t| t.is_finite() && *t > 0.0),
                iso: e.iso.filter(|i| *i > 0),
                // Negativicer's own compensation is an EV offset: positive means less light
                compensation_ev: e.compensation_ev.filter(|c| c.is_finite()).map(|c| -c as f32),
                // the old roll file names no filters per frame
                filter_ev: None,
                gps: match (e.gps_latitude, e.gps_longitude) {
                    (Some(la), Some(lo)) if la.abs() <= 90.0 && lo.abs() <= 180.0 => Some((la, lo)),
                    _ => None,
                },
                // spot readings only: a reading with no place on the photo or no zone is the scene's average
                metering: e
                    .metering_points
                    .iter()
                    .filter_map(|m| Some(MeteringPoint { x: m.x?, y: m.y?, zone: m.zone?, ev: m.ev_at_iso.unwrap_or(f32::NAN) }))
                    .filter(|m| (0.0..=1.0).contains(&m.x) && (0.0..=1.0).contains(&m.y) && m.zone.is_finite())
                    .collect(),
                image: image.unwrap_or_default(),
                // the lens a frame names when it isn't the roll's (focal length unknown)
                lens: Some(e.lens_name.trim()).filter(|l| !l.is_empty() && *l != lens.name.trim()).map(str::to_string).unwrap_or_default(),
                focal_mm: None,
                image_frame: None,
            }
        })
        .collect();
    frames.sort_by_key(|f| f.number);
    frames.dedup_by_key(|f| f.number);
    let apertures: Vec<f32> = [lens.min_aperture, lens.max_aperture].into_iter().flatten().filter(|a| a.is_finite() && *a > 0.0).collect();
    Ok(FilmRoll {
        source: path.to_string(),
        name,
        number: root.roll.roll_number,
        camera: camera.name.trim().to_string(),
        format: film_format(&camera.capture_format).to_string(),
        lens: lens.name.trim().to_string(),
        focal_mm: lens.focal_length_mm.filter(|f| f.is_finite() && *f > 0.0),
        max_aperture: apertures.into_iter().reduce(f32::min),
        film: RollFilm {
            brand: film.brand.trim().to_string(),
            name: if film_name.is_empty() { snapshot.trim().to_string() } else { film_name },
            iso: film.box_iso.filter(|i| *i > 0),
            kind: film_kind(&film.stock_type).to_string(),
        },
        development: Development {
            developer,
            dilution: if dev.dilution.trim().is_empty() { split } else { dev.dilution.trim().replace(':', "+") },
            seconds: dev.minutes.filter(|m| m.is_finite() && *m > 0.0).map(|m| (m * 60.0).round() as u32),
            temperature_c: dev.temperature_c.filter(|t| t.is_finite()),
            push_pull: dev.push_pull.filter(|p| p.is_finite()).map(|p| p.round().clamp(-3.0, 3.0) as i8).unwrap_or(0),
            zone_development: 0,
        },
        keywords: root
            .roll
            .keywords
            .iter()
            .flat_map(|k| k.split([',', ' ']).map(str::trim).filter(|k| !k.is_empty()).map(str::to_string).collect::<Vec<_>>())
            .collect(),
        frames,
        shutter_measurements: camera
            .shutter_measurements
            .iter()
            .filter_map(|m| {
                let nominal = m.nominal_seconds.filter(|n| n.is_finite() && *n > 0.0)?;
                let samples: Vec<f64> = m.samples.iter().copied().filter(|s| s.is_finite() && *s > 0.0).collect();
                (!samples.is_empty()).then(|| (nominal, samples.iter().sum::<f64>() / samples.len() as f64))
            })
            .collect(),
        pairing: Pairing::default(),
        applied: Vec::new(),
    })
}

/// The frame's phone photo, read from the roll file when it is still where it was (`None` when
/// the frame has none or the file moved).
pub fn frame_image(roll: &FilmRoll, frame: i64) -> Option<Vec<u8>> {
    let f = roll.frame(frame)?;
    if f.image.is_empty() {
        return None;
    }
    let bytes = lightcraft_catalog::safe_file::read_regular(&roll.source, MAX_FILE).ok()?;
    let limits = craft_zip::Limits { max_entries: 10_000, max_total_bytes: MAX_FILE };
    let mut zip = craft_zip::Archive::open(&bytes, limits).ok()?;
    zip.read(&f.image, MAX_IMAGE).ok().flatten()
}

/// The frame's phone photo fitted in `max` × `max`, upright, as 8-bit sRGB (`None` as for
/// [`frame_image`], or when it isn't a plain JPEG).
pub fn frame_thumbnail(roll: &FilmRoll, frame: i64, max: u32) -> Option<lightcraft_raster::Rgba8> {
    let bytes = frame_image(roll, frame)?;
    let (img, orientation) = lightcraft_codecs::decode_jpeg_srgb8_fit(&bytes, max, max).ok().flatten()?;
    Some(img.into_oriented(lightcraft_geom::Orientation::from_exif(orientation)))
}

// ---- texts ----

fn seconds_text(t: f64) -> String {
    if t < 1.0 { format!("1/{}s", (1.0 / t).round()) } else { format!("{}s", (t * 10.0).round() / 10.0) }
}

/// The measured speed for nominal `t`: the closest measurement within 1/6 stop.
fn measured(roll: &FilmRoll, t: f64) -> Option<f64> {
    roll.shutter_measurements
        .iter()
        .map(|(n, m)| ((n / t).log2().abs(), *m))
        .filter(|(d, _)| *d <= 1.0 / 6.0 + 1e-9)
        .min_by(|a, b| a.0.total_cmp(&b.0))
        .map(|(_, m)| m)
}

/// A frame's exposure in one line: `1/250s f/16 ISO 400 +0.5 EV`, with the measured speed when
/// the roll's pairing asks for it.
pub fn exposure_text(roll: &FilmRoll, f: &RollFrame) -> String {
    let mut parts = Vec::new();
    if let Some(t) = f.shutter_seconds {
        let mut s = seconds_text(t);
        if roll.pairing.measured_shutter
            && let Some(m) = measured(roll, t)
        {
            s.push_str(&format!(" (measured {})", seconds_text(m)));
        }
        parts.push(s);
    }
    if let Some(a) = f.aperture {
        parts.push(format!("f/{a}"));
    }
    if let Some(i) = f.iso {
        parts.push(format!("ISO {i}"));
    }
    if let Some(c) = f.compensation_ev.filter(|c| *c != 0.0) {
        parts.push(format!("{c:+} EV"));
    }
    parts.join(" ")
}

fn film_name(roll: &FilmRoll) -> String {
    match (roll.film.brand.trim(), roll.film.name.trim()) {
        (_, "") => String::new(),
        ("", n) => n.to_string(),
        (b, n) if n.to_lowercase().starts_with(&b.to_lowercase()) => n.to_string(),
        (b, n) => format!("{b} {n}"),
    }
}

// ---- pairing ----

/// The number a file name ends in, before its extension (`roll2_00003.ARW` → 3).
fn file_number(name: &str) -> Option<i64> {
    let stem = name.rsplit_once('.').map_or(name, |(s, _)| s);
    let digits = stem.len() - stem.trim_end_matches(|c: char| c.is_ascii_digit()).len();
    stem.get(stem.len() - digits..).filter(|d| !d.is_empty() && d.len() <= 12)?.parse().ok()
}

/// Which frame each scan (id, file name) is paired with.
fn pair(roll: &FilmRoll, scans: &[(PhotoId, String)]) -> Vec<(PhotoId, i64)> {
    let numbers: HashSet<i64> = roll.frames.iter().map(|f| f.number).collect();
    let by_number =
        || -> Vec<(PhotoId, i64)> { scans.iter().filter_map(|(id, n)| file_number(n).filter(|k| numbers.contains(k)).map(|k| (*id, k))).collect() };
    let by_order = || -> Vec<(PhotoId, i64)> {
        let mut named: Vec<&(PhotoId, String)> = scans.iter().filter(|(_, n)| file_number(n).is_some()).collect();
        named.sort_by(|a, b| a.1.cmp(&b.1));
        if roll.pairing.reversed {
            named.reverse();
        }
        let first = roll.pairing.first_frame.or(roll.frames.first().map(|f| f.number)).unwrap_or(1);
        named.iter().map(|(id, _)| *id).zip(roll.frames.iter().filter(|f| f.number >= first).map(|f| f.number)).collect()
    };
    let mut pairs = match roll.pairing.mode {
        PairingMode::FileNumber => by_number(),
        PairingMode::Order => by_order(),
        PairingMode::Automatic => {
            let numbered = by_number();
            if !numbered.is_empty() {
                numbered
            } else if scans.iter().filter(|(_, n)| file_number(n).is_some()).count() == roll.frames.len() {
                by_order()
            } else {
                Vec::new()
            }
        }
    };
    // pairing by hand wins: those scans, and the frames they took, leave the rest
    let taken: HashSet<i64> = roll.pairing.manual.iter().filter_map(|(_, f)| *f).collect();
    let manual: HashSet<PhotoId> = roll.pairing.manual.iter().map(|(id, _)| *id).collect();
    pairs.retain(|(id, f)| !manual.contains(id) && !taken.contains(f));
    let present: HashSet<PhotoId> = scans.iter().map(|(id, _)| *id).collect();
    pairs.extend(roll.pairing.manual.iter().filter_map(|(id, f)| Some((*id, (*f)?))).filter(|(id, f)| present.contains(id) && numbers.contains(f)));
    pairs.sort_by_key(|(_, f)| *f);
    pairs
}

// ---- what the notes put into a scan ----

/// One field of a scan: its value before the notes and with them. A field the user changed after
/// the notes set it is theirs and stays.
fn field<T: Clone + PartialEq>(cur: &T, prev: Option<(&T, &T)>, value: Option<T>, replace: bool, empty: bool) -> (T, T) {
    let before = match prev {
        Some((b, s)) if cur == s => b.clone(),
        Some(_) => return (cur.clone(), cur.clone()),
        None => cur.clone(),
    };
    let new = match value {
        Some(v) if replace || empty => v,
        _ => before.clone(),
    };
    (before, new)
}

fn is_default<T: Default + PartialEq>(v: &T) -> bool {
    *v == T::default()
}

/// The scan's metadata before the notes and with frame `frame`'s (`None`: without notes).
fn notes_meta(roll: &FilmRoll, cur: &Meta, prev: Option<&Applied>, frame: Option<&RollFrame>) -> (Meta, Meta) {
    let (mut b, mut n) = (cur.clone(), cur.clone());
    let on = frame.is_some();
    let camera = (on && !roll.camera.is_empty()).then(|| roll.camera.clone());
    let (make, model) = match &camera {
        Some(c) => match c.split_once(' ') {
            Some((m, rest)) => (Some(m.to_string()), Some(rest.trim().to_string())),
            None => (Some(String::new()), Some(c.clone())),
        },
        None => (None, None),
    };
    let f = frame.cloned().unwrap_or_default();
    // the frame's own lens (changed during the roll), else the roll's
    let (lens, focal) = if f.lens.is_empty() { (roll.lens.clone(), roll.focal_mm) } else { (f.lens.clone(), f.focal_mm) };
    let lens = (on && !lens.is_empty()).then_some(lens);
    // the scanning camera's values are not the frame's: they are replaced (a frame that leaves one
    // out leaves it empty), and the scan's own values come back with the notes taken off
    macro_rules! put {
        ($name:ident, $value:expr, $replace:expr) => {{
            let empty = is_default(&cur.$name);
            let (x, y) = field(&cur.$name, prev.map(|a| (&a.before.$name, &a.set.$name)), $value, $replace, empty);
            b.$name = x;
            n.$name = y;
        }};
    }
    put!(make, make, true);
    put!(camera, model, true);
    put!(serial_number, camera.as_ref().map(|_| String::new()), true);
    put!(lens_make, lens.as_ref().map(|l| l.split_whitespace().next().unwrap_or_default().to_string()), true);
    put!(lens, lens.clone(), true);
    put!(focal_mm, on.then_some(focal), true);
    put!(aperture, on.then_some(f.aperture), true);
    let shutter = f.shutter_seconds.and_then(lightcraft_meta::format_exposure_time).unwrap_or_default();
    put!(exposure_time, on.then_some(f.shutter_seconds), true);
    put!(shutter, on.then_some(shutter), true);
    put!(iso, on.then_some(f.iso), true);
    put!(exposure_bias, on.then_some(f.compensation_ev.filter(|c| *c != 0.0)), true);
    put!(flash, on.then_some(None), true);
    put!(gps, f.gps.map(Some), false);
    // keywords: the ones the notes added before come off, the film's and the roll's go on
    let added: Vec<String> = prev.map(|a| a.set.keywords.iter().filter(|k| !a.before.keywords.contains(k)).cloned().collect()).unwrap_or_default();
    b.keywords = cur.keywords.iter().filter(|k| !added.contains(k)).cloned().collect();
    n.keywords = b.keywords.clone();
    if on {
        let mut seen: HashSet<String> = n.keywords.iter().map(|k| k.to_lowercase()).collect();
        for k in std::iter::once(film_name(roll)).chain(roll.keywords.iter().cloned()) {
            let k = lightcraft_catalog::keywords::clean(&k);
            if !k.is_empty() && seen.insert(k.to_lowercase()) {
                n.keywords.push(k);
            }
        }
    }
    (b, n)
}

/// A frame's UTC time as a capture time in this computer's time zone, as a camera's clock records it.
fn local_time(taken: &str) -> Option<String> {
    let t = chrono::DateTime::parse_from_rfc3339(taken).ok()?;
    Some(crate::import::local_civil(t.timestamp()))
}

// ---- the session side ----

/// The library's photos directly in folder `key` (id, file name), by file name.
fn scans_in(s: &Session, key: &str) -> Vec<(PhotoId, String)> {
    let mut v: Vec<(PhotoId, String)> = s
        .catalog
        .photos()
        .filter(|p| p.in_library() && lightcraft_catalog::folder_of(p).as_deref() == Some(key))
        .map(|p| (p.id, p.file_name.clone()))
        .collect();
    v.sort_by(|a, b| a.1.cmp(&b.1));
    v
}

/// The folder a command is about: `folder`, else the folder of `id`, of the active photo or of the
/// first selected one.
fn folder_param(s: &mut Session, p: &Value, c: &str) -> Result<String> {
    if let Some(f) = str_param(p, "folder") {
        return Ok(lightcraft_catalog::query::folder_key(f));
    }
    let id = match p.get("id").and_then(Value::as_u64) {
        Some(id) => Some(PhotoId(id)),
        None => s.active().or_else(|| s.targets(p).ok().and_then(|t| t.first().copied())),
    };
    id.and_then(|id| s.catalog.photo(id))
        .and_then(|p| lightcraft_catalog::folder_of(p))
        .ok_or_else(|| bad(c, "no folder: choose a scan of the roll (a photo of the library, in a folder) or give `folder`"))
}

fn roll_of(s: &Session, folder: &str, c: &str) -> Result<FilmRoll> {
    s.catalog.folder_roll(folder).cloned().ok_or_else(|| bad(c, format!("no film roll is kept with {folder}: import its notes first")))
}

/// Pairs the folder's scans with `roll`'s frames again and puts the notes into them (and takes
/// them off the scans no longer paired): the ops, with the roll as it now is.
fn reapply(s: &Session, folder: &str, mut roll: FilmRoll, ops: &mut Vec<Op>) -> (FilmRoll, Vec<PhotoId>, Vec<PhotoId>) {
    let scans = scans_in(s, folder);
    let pairs: BTreeMap<PhotoId, i64> = pair(&roll, &scans).into_iter().collect();
    let previous: BTreeMap<PhotoId, Applied> = roll.applied.drain(..).map(|a| (a.id, a)).collect();
    let (mut gps, mut times) = (Vec::new(), Vec::new());
    let ids: Vec<PhotoId> =
        scans.iter().map(|(id, _)| *id).chain(previous.keys().copied()).collect::<std::collections::BTreeSet<_>>().into_iter().collect();
    for id in ids {
        let Some(ph) = s.catalog.photo(id) else { continue };
        let prev = previous.get(&id);
        let frame = pairs.get(&id).and_then(|n| roll.frame(*n)).cloned();
        let (before, set) = notes_meta(&roll, &ph.meta, prev, frame.as_ref());
        if set != ph.meta {
            if set.gps != ph.meta.gps {
                gps.push(id);
            }
            ops.push(Op::SetMeta { id, meta: Box::new(set.clone()) });
        }
        // the capture time: the frame's, or back to the scan's own
        let cur = ph.captured.clone();
        let captured_before = match prev {
            Some(a) if a.captured_set == cur => a.captured_before.clone(),
            _ => cur.clone(),
        };
        let typed = prev.is_some_and(|a| a.captured_set != cur);
        let captured_set = if typed { cur.clone() } else { frame.as_ref().and_then(|f| local_time(&f.taken)).or(captured_before.clone()) };
        if captured_set != cur {
            ops.push(Op::SetCaptured { id, captured: captured_set.clone() });
            times.push(id);
        }
        if let Some(f) = frame {
            roll.applied.push(Applied { id, frame: f.number, before: Box::new(before), set: Box::new(set), captured_before, captured_set });
        }
    }
    (roll, gps, times)
}

fn commit_roll(s: &mut Session, label: &str, folder: &str, roll: Option<FilmRoll>, mut ops: Vec<Op>) -> Result<()> {
    ops.push(s.catalog.folder_roll_op(folder, roll));
    s.commit(label, Op::Batch { ops })
}

/// The film preset for the roll's film: Monochrome for black-and-white film, else the preset
/// named like the film (`Portra 400`, or `Kodak Portra 400`), else none (the photo's own stays).
fn preset_for(film: &RollFilm) -> Option<&'static str> {
    use lightcraft_pipeline::negative::film::Preset;
    if film.kind == "bw" {
        return Preset::parse("Monochrome").map(|p| p.name);
    }
    if film.name.is_empty() {
        return None;
    }
    Preset::parse(&film.name).or_else(|| Preset::parse(&format!("{} {}", film.brand, film.name))).map(|p| p.name)
}

/// The ops that turn Convert Negative on for `ids` with the roll's preset, each scan without a
/// measurement converting with one of the first (none when it can't be measured: the preset's
/// typical mask stands in).
fn convert_ops(s: &mut Session, roll: &FilmRoll, ids: &[PhotoId], c: &str) -> Vec<Op> {
    let Some(&first) = ids.first() else { return Vec::new() };
    let preset = preset_for(&roll.film);
    let needs = ids.iter().any(|id| s.develop_of(*id).is_none_or(|d| d.negative.measured.is_none()));
    let measured = if needs {
        let neutral = s.develop_of(first).unwrap_or_default().negative.measure_neutral;
        super::negative::measure(s, first, super::negative::DEFAULT_BORDER, neutral, c).ok()
    } else {
        None
    };
    let mut ops = Vec::new();
    for id in ids {
        let mut d = (*s.develop_of(*id).unwrap_or_default()).clone();
        d.set_section_enabled("negative", true);
        d.negative.enabled = true;
        if let Some(name) = preset {
            d.negative.preset = name.to_string();
        }
        if d.negative.measured.is_none() {
            d.negative.measured = measured;
        }
        ops.extend(s.develop_op(*id, d, "Import Film Roll"));
    }
    ops
}

fn status(s: &Session, folder: &str, roll: &FilmRoll) -> Value {
    let scans = scans_in(s, folder);
    let paired: BTreeMap<PhotoId, i64> = roll.applied.iter().map(|a| (a.id, a.frame)).collect();
    json!({
        "folder": folder,
        "source": roll.source,
        "sourceFound": std::path::Path::new(&roll.source).is_file(),
        "name": roll.name,
        "number": roll.number,
        "camera": roll.camera,
        "format": roll.format,
        "lens": roll.lens,
        "focalMm": roll.focal_mm,
        "maxAperture": roll.max_aperture,
        "film": {"brand": roll.film.brand, "name": roll.film.name, "iso": roll.film.iso, "kind": roll.film.kind, "preset": preset_for(&roll.film)},
        "development": {
            "developer": roll.development.developer,
            "dilution": roll.development.dilution,
            "seconds": roll.development.seconds,
            "temperatureC": roll.development.temperature_c,
            "pushPull": roll.development.push_pull,
            "zoneDevelopment": zones::development_text(roll.development.zone_development),
        },
        "keywords": roll.keywords,
        "pairing": {
            "mode": roll.pairing.mode,
            "firstFrame": roll.pairing.first_frame,
            "reversed": roll.pairing.reversed,
            "measuredShutter": roll.pairing.measured_shutter,
            "measuredShutterAvailable": !roll.shutter_measurements.is_empty(),
            "manual": roll.pairing.manual.iter().map(|(id, f)| json!({"id": id.0, "frame": f})).collect::<Vec<_>>(),
        },
        "scans": scans.len(),
        "paired": paired.len(),
        "frames": roll.frames.iter().map(|f| {
            let scan = roll.applied.iter().find(|a| a.frame == f.number).map(|a| a.id.0);
            let set_ev = zones::exposure_ev(roll, f);
            json!({
                "number": f.number,
                "scan": scan,
                "taken": f.taken,
                "exposure": exposure_text(roll, f),
                "lens": if f.lens.is_empty() { &roll.lens } else { &f.lens },
                "aperture": f.aperture,
                "shutterSeconds": f.shutter_seconds,
                "iso": f.iso,
                "compensationEv": f.compensation_ev,
                "gps": f.gps.map(|(la, lo)| json!([la, lo])),
                "metering": f.metering.iter().map(|m| json!({
                    "x": m.x,
                    "y": m.y,
                    "zone": m.zone,
                    "ev": m.ev.is_finite().then_some(m.ev),
                    "onFrame": zones::on_frame(f, m),
                    "exposedZone": set_ev.and_then(|ev| zones::zone_at(m, ev)),
                })).collect::<Vec<_>>(),
                "exposureEv": set_ev,
                "zonePlan": zones::plan(f).map(|p| json!({
                    "exposureEv": p.exposure_ev,
                    "shutterSeconds": f.aperture.map(|n| zones::shutter_for(p.exposure_ev - f.filter_ev.unwrap_or(0.0), n)),
                    "highlightFalls": p.highlight.map(|(_, z)| z),
                    "development": zones::development_text(p.development),
                })),
                "image": !f.image.is_empty(),
                "imageFrame": f.image_frame,
            })
        }).collect::<Vec<_>>(),
    })
}

fn import(s: &mut Session, p: &Value) -> Result<Value> {
    const C: &str = "roll.import";
    let path = str_param(p, "path").ok_or_else(|| bad(C, "missing `path` (an .nfr or .negativicer roll file, or its roll.json)"))?;
    let folder = folder_param(s, p, C)?;
    if scans_in(s, &folder).is_empty() {
        return Err(bad(C, format!("{folder} holds no scans of the library: import the roll's scans first")));
    }
    let bytes = lightcraft_catalog::safe_file::read_regular(path, MAX_FILE).map_err(|e| bad(C, format!("{path}: {e}")))?;
    let mut roll = roll_from(&bytes, path).map_err(|e| bad(C, e))?;
    if roll.frames.is_empty() {
        return Err(bad(C, "the roll has no frames"));
    }
    // a roll imported again keeps how its scans were paired, and corrects only its own values
    if let Some(old) = s.catalog.folder_roll(&folder) {
        roll.pairing = old.pairing.clone();
        roll.applied = old.applied.clone();
    }
    set_pairing(&mut roll.pairing, p, C)?;
    let mut ops = Vec::new();
    let (roll, gps, times) = reapply(s, &folder, roll, &mut ops);
    if bool_or(p, "convert", true) {
        let ids: Vec<PhotoId> = roll.applied.iter().map(|a| a.id).collect();
        let more = convert_ops(s, &roll, &ids, C);
        ops.extend(more);
    }
    commit_roll(s, "Import Film Roll", &folder, Some(roll.clone()), ops)?;
    s.own_gps(gps);
    s.own_captured(times);
    Ok(status(s, &folder, &roll))
}

fn set_pairing(pairing: &mut Pairing, p: &Value, c: &str) -> Result<()> {
    if let Some(m) = p.get("mode").filter(|v| !v.is_null()) {
        pairing.mode = serde_json::from_value(m.clone()).map_err(|_| bad(c, "`mode` must be automatic, fileNumber or order"))?;
    }
    match p.get("firstFrame") {
        None => {}
        Some(Value::Null) => pairing.first_frame = None,
        Some(v) => pairing.first_frame = Some(v.as_i64().ok_or_else(|| bad(c, "`firstFrame` must be a frame number"))?),
    }
    if let Some(v) = p.get("reversed") {
        pairing.reversed = v.as_bool().ok_or_else(|| bad(c, "`reversed` must be true or false"))?;
    }
    if let Some(v) = p.get("measuredShutter") {
        pairing.measured_shutter = v.as_bool().ok_or_else(|| bad(c, "`measuredShutter` must be true or false"))?;
    }
    Ok(())
}

fn get(s: &mut Session, p: &Value) -> Result<Value> {
    const C: &str = "roll.get";
    let folder = folder_param(s, p, C)?;
    match s.catalog.folder_roll(&folder) {
        Some(roll) => Ok(status(s, &folder, roll)),
        None => Ok(json!({"folder": folder, "roll": null, "scans": scans_in(s, &folder).len()})),
    }
}

fn set(s: &mut Session, p: &Value) -> Result<Value> {
    const C: &str = "roll.pair";
    let folder = folder_param(s, p, C)?;
    let mut roll = roll_of(s, &folder, C)?;
    set_pairing(&mut roll.pairing, p, C)?;
    let mut ops = Vec::new();
    let (roll, gps, times) = reapply(s, &folder, roll, &mut ops);
    commit_roll(s, "Pair Film Roll", &folder, Some(roll.clone()), ops)?;
    s.own_gps(gps);
    s.own_captured(times);
    Ok(status(s, &folder, &roll))
}

fn assign(s: &mut Session, p: &Value) -> Result<Value> {
    const C: &str = "roll.assign";
    let id = match p.get("id").and_then(Value::as_u64) {
        Some(id) => PhotoId(id),
        None => s.active().ok_or_else(|| bad(C, "no scan: give `id` or choose one"))?,
    };
    let folder =
        s.catalog.photo(id).and_then(|p| lightcraft_catalog::folder_of(p)).ok_or_else(|| bad(C, "that photo is in no folder of the library"))?;
    let mut roll = roll_of(s, &folder, C)?;
    let frame = match p.get("frame") {
        Some(Value::Null) => None,
        Some(v) => {
            Some(v.as_i64().filter(|n| roll.frame(*n).is_some()).ok_or_else(|| bad(C, "`frame` must be a frame of the roll, or null for none"))?)
        }
        None => return Err(bad(C, "missing `frame` (a frame number, or null for none)")),
    };
    roll.pairing.manual.retain(|(m, _)| *m != id);
    roll.pairing.manual.push((id, frame));
    let mut ops = Vec::new();
    let (roll, gps, times) = reapply(s, &folder, roll, &mut ops);
    commit_roll(s, "Pair Scan with Frame", &folder, Some(roll.clone()), ops)?;
    s.own_gps(gps);
    s.own_captured(times);
    Ok(status(s, &folder, &roll))
}

fn remove(s: &mut Session, p: &Value) -> Result<Value> {
    const C: &str = "roll.remove";
    let folder = folder_param(s, p, C)?;
    let mut roll = roll_of(s, &folder, C)?;
    let n = roll.applied.len();
    roll.frames.clear();
    let mut ops = Vec::new();
    // with no frames left, every scan gets back its own values (those the user typed stay)
    let (_, gps, times) = reapply(s, &folder, roll, &mut ops);
    commit_roll(s, "Remove Roll Notes", &folder, None, ops)?;
    s.own_gps(gps);
    s.own_captured(times);
    Ok(json!({"folder": folder, "removedFrom": n}))
}

fn develop(s: &mut Session, p: &Value) -> Result<Value> {
    const C: &str = "roll.develop";
    let folder = folder_param(s, p, C)?;
    let from = match p.get("from").and_then(Value::as_u64) {
        Some(id) => PhotoId(id),
        None => s.active().ok_or_else(|| bad(C, "no scan to develop the roll like: give `from` or choose one"))?,
    };
    let source = s.develop_of(from).unwrap_or_default();
    if !source.negative.enabled {
        return Err(bad(C, "that scan isn't converted: turn Convert Negative on for it first"));
    }
    let ids: Vec<PhotoId> = scans_in(s, &folder).into_iter().map(|(id, _)| id).filter(|id| *id != from).collect();
    let mut ops = Vec::new();
    for id in &ids {
        let mut d = (*s.develop_of(*id).unwrap_or_default()).clone();
        d.set_section_enabled("negative", true);
        d.negative = source.negative.clone();
        ops.extend(s.develop_op(*id, d, "Develop Roll Like This"));
    }
    let n = ops.len();
    if !ops.is_empty() {
        s.commit("Develop Roll Like This", Op::Batch { ops })?;
    }
    Ok(json!({"folder": folder, "changed": n}))
}

pub fn specs() -> Vec<CommandSpec> {
    vec![
        cmd!(
            "roll.import",
            "Import Film Roll Notes",
            [],
            None,
            "{path: an .nfr or .negativicer roll file, or its roll.json, folder?: the scans' folder (default: the active scan's), mode?: automatic|fileNumber|order, firstFrame?, reversed?, measuredShutter?, convert?: bool (default true: Convert Negative on with the film's preset, one measurement of the first scan for the roll)} → the roll (see roll.get) — keeps the roll with the folder and pairs its scans with the frames: each takes its frame's camera, lens, exposure, capture time (UTC to this computer's time zone) and position in place of the scanning camera's, and the film's name as a keyword. Imported again, it corrects only its own values; one undo step",
            has_active,
            import
        ),
        cmd!(
            read "roll.get",
            "Film Roll",
            [],
            None,
            "{folder? | id?} → {folder, source, sourceFound, name, number, camera, format, lens, focalMm, maxAperture, film, development, keywords, pairing, scans, paired, frames: [{number, scan, taken, exposure, lens (the frame's, also when changed during the roll), aperture, shutterSeconds, iso, compensationEv, gps, metering: [{x, y, zone, ev, onFrame, exposedZone}], exposureEv, zonePlan: {exposureEv, shutterSeconds, highlightFalls, development} | null, image, imageFrame}]} (Zone System: a reading of ev falls in zone 5 + ev − exposureEv; the plan places the darkest-placed reading and says the development the brightest asks for), or {folder, roll: null, scans} when no roll is kept with the folder",
            always,
            get
        ),
        cmd!(
            "roll.pair",
            "Pair Film Roll",
            [],
            None,
            "{folder?, mode?: automatic|fileNumber|order, firstFrame?: number|null, reversed?: bool, measuredShutter?: bool} → the roll — pairs the scans with the frames again: automatic (the default) pairs by the number file names end in when one is a frame's, else by file-name order when there are as many scans as frames; scans paired by hand keep their frame",
            always,
            set
        ),
        cmd!(
            "roll.assign",
            "Pair Scan with Frame",
            [],
            None,
            "{id?: the scan (default: the active photo), frame: number|null} → the roll — pairs the scan with that frame (null: none), whatever the pairing mode says",
            has_active,
            assign
        ),
        cmd!(
            "roll.remove",
            "Remove Roll Notes",
            [],
            None,
            "{folder?} → {folder, removedFrom} — forgets the roll and takes its values off the scans (what the user typed stays)",
            always,
            remove
        ),
        cmd!(
            "roll.develop",
            "Develop Roll Like This",
            [],
            None,
            "{folder?, from?: the scan (default: the active photo)} → {folder, changed} — gives every scan of the folder the conversion of `from` (Convert Negative: preset, measurement, picks and sliders), as a lab develops a roll; one undo step",
            has_active,
            develop
        ),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    const JSON: &str = r#"{"format":"negativicer-roll","version":2,
        "camera":{"name":"Yashica FX-3","captureFormat":"35mm_135","shutterMeasurements":[{"nominalSeconds":0.004,"samples":[0.008,0.008]}]},
        "lens":{"name":"Yashica ML 50mm","focalLengthMM":50,"minAperture":16,"maxAperture":1.9},
        "film":{"brand":"AgfaPhoto","name":"APX400","boxISO":400,"stockType":"bw"},
        "frameImages":{"1":"frames/1.jpg"},
        "roll":{"rollNumber":2,"keywords":"street berlin","development":{"developer":"Rodinal (1+25)","minutes":9.5,"temperatureC":20,"pushPull":5},
          "exposures":[
            {"frameNumber":2,"timestamp":"2026-11-15T12:50:00Z","apertureLabel":"-","shutterSeconds":0.004,"iso":400},
            {"frameNumber":1,"timestamp":"2026-11-15T12:49:32Z","apertureLabel":"f/16","shutterSeconds":0.004,"iso":400,"compensationEV":0.5,
             "meteringPoints":[{"evAtISO":12,"zone":5,"x":0.5,"y":0.4},{"evAtISO":11}]}]}}"#;

    fn roll() -> FilmRoll {
        let mut w = craft_zip::Writer::new();
        w.add("Rolle-2/roll.json", JSON.as_bytes(), craft_zip::Compression::Deflated).unwrap();
        roll_from(&w.finish().unwrap(), "/x/Rolle-2.negativicer").unwrap()
    }

    #[test]
    fn a_roll_file_maps_onto_the_roll() {
        let r = roll();
        assert_eq!((r.name.as_str(), r.number, r.format.as_str()), ("Rolle-2", Some(2), "35mm"));
        assert_eq!(r.max_aperture, Some(1.9), "the widest opening is the smaller f-number");
        assert_eq!((r.development.developer.as_str(), r.development.dilution.as_str()), ("Rodinal", "1+25"));
        assert_eq!((r.development.seconds, r.development.push_pull), (Some(570), 3));
        assert!(r.frames.windows(2).all(|w| w[0].number < w[1].number));
        assert_eq!(r.frames[0].metering.len(), 1, "only spot readings");
        assert_eq!(r.frames[0].image, "Rolle-2/frames/1.jpg");
        assert_eq!(r.frames[1].aperture, None, "`-` is no aperture");
        assert_eq!(exposure_text(&r, &r.frames[0]), "1/250s f/16 ISO 400 -0.5 EV"); // Negativicer: + was less light
        let mut m = r.clone();
        m.pairing.measured_shutter = true;
        assert!(exposure_text(&m, &m.frames[0]).contains("measured 1/125s"));
        m.shutter_measurements = vec![(0.002, 0.003)];
        assert!(!exposure_text(&m, &m.frames[0]).contains("measured"), "a measurement a stop away isn't this speed's");
        assert!(read_file(br#"{"format":"something-else"}"#).is_err());
        assert_eq!(split_dilution("D-76 stock"), ("D-76".into(), "stock".into()));
        assert_eq!(split_dilution("Rodinal 1:50"), ("Rodinal".into(), "1+50".into()));
        assert_eq!(split_dilution("HC-110"), ("HC-110".into(), String::new()));
    }

    #[test]
    fn scans_pair_by_number_order_or_hand() {
        let mut r = roll();
        let scans = |names: &[&str]| names.iter().enumerate().map(|(i, n)| (PhotoId(i as u64 + 1), n.to_string())).collect::<Vec<_>>();
        // file numbers that are frames
        assert_eq!(pair(&r, &scans(&["roll_002.ARW", "roll_001.ARW"])), [(PhotoId(2), 1), (PhotoId(1), 2)]);
        // a camera counter isn't a frame: as many scans as frames go by order
        let counter = scans(&["_A7_2294.ARW", "_A7_2295.ARW"]);
        assert_eq!(pair(&r, &counter), [(PhotoId(1), 1), (PhotoId(2), 2)]);
        r.pairing.reversed = true;
        assert_eq!(pair(&r, &counter), [(PhotoId(2), 1), (PhotoId(1), 2)], "a roll scanned from its end");
        r.pairing.reversed = false;
        assert!(pair(&r, &scans(&["_A7_2294.ARW"])).is_empty(), "automatic pairs nothing it can't be sure of");
        r.pairing.mode = PairingMode::Order;
        r.pairing.first_frame = Some(2);
        assert_eq!(pair(&r, &counter), [(PhotoId(1), 2)]);
        r.pairing.manual = vec![(PhotoId(2), Some(2)), (PhotoId(1), None)];
        assert_eq!(pair(&r, &counter), [(PhotoId(2), 2)], "pairing by hand wins");
    }

    #[test]
    fn notes_replace_the_scanners_values_keep_typed_ones_and_come_off() {
        let r = roll();
        let scan = Meta { make: "Sony".into(), camera: "ILCE-7M3".into(), aperture: Some(8.0), keywords: vec!["mine".into()], ..Default::default() };
        let (before, set) = notes_meta(&r, &scan, None, Some(&r.frames[0]));
        assert_eq!((set.make.as_str(), set.camera.as_str(), set.aperture), ("Yashica", "FX-3", Some(16.0)));
        assert!(set.keywords.contains(&"AgfaPhoto APX400".to_string()) && set.keywords.contains(&"mine".to_string()));
        let applied = Applied { id: PhotoId(1), frame: 1, before: Box::new(before), set: Box::new(set.clone()), ..Default::default() };
        // the user types a camera; pairing with another frame keeps it
        let typed = Meta { camera: "FX-3 Super".into(), ..set.clone() };
        let (_, again) = notes_meta(&r, &typed, Some(&applied), Some(&r.frames[1]));
        assert_eq!((again.camera.as_str(), again.aperture), ("FX-3 Super", None));
        // taken off: the scanner's values back, the typed one stays
        let (_, off) = notes_meta(&r, &typed, Some(&applied), None);
        assert_eq!((off.make.as_str(), off.camera.as_str(), off.aperture), ("Sony", "FX-3 Super", Some(8.0)));
        assert_eq!(off.keywords, ["mine"]);
    }

    #[test]
    fn a_moved_roll_file_shows_no_photo() {
        assert_eq!(frame_image(&roll(), 1), None);
    }

    const NFR: &str = r#"{"format":"nfr","specVersion":"1.3","generator":{"name":"Test","version":"1"},
        "exportedAt":"2026-12-14T18:00:00+01:00","futureField":{"ignored":true},
        "roll":{"id":"r","number":7,"title":"Viktualienmarkt","keywords":["street"," rain "]},
        "camera":{"name":"Yashica FX-3","format":"135","shutterMeasurements":[{"nominalSeconds":0.004,"measuredSeconds":[0.005,0.005]}]},
        "lenses":[{"id":"a","name":"Zoom","maxAperture":4},{"id":"b","name":"Yashica ML 50mm","focalLengthMM":50,"maxAperture":1.9}],
        "film":{"brand":"Kodak","name":"Tri-X 400","type":"bwNegative","boxISO":400},
        "development":{"developer":"Rodinal","dilution":"1:50","pushPullStops":1,"timeMinutes":11,"temperatureC":20},
        "frames":[
          {"number":3,"blank":true},
          {"number":2,"lensId":"b","takenAt":"2026-12-14T15:43:00+01:00","aperture":8,"shutterSeconds":0.004,"iso":400},
          {"number":1,"lensId":"b","takenAt":"2026-12-14T15:42:07+01:00","aperture":11,"shutterSeconds":0.004,"iso":400,
           "exposureCompensationEV":-0.5,"image":"frames/01.jpg","location":{"latitude":48.1351,"longitude":11.582},
           "metering":{"ev100":12,"points":[{"ev100":12,"zone":5,"x":0.5,"y":0.4},{"ev100":10}]}}]}"#;

    #[test]
    fn an_nfr_file_maps_onto_the_roll() {
        let mut w = craft_zip::Writer::new();
        w.add("roll.json", NFR.as_bytes(), craft_zip::Compression::Deflated).unwrap();
        let r = roll_from(&w.finish().unwrap(), "/x/Roll 7.nfr").unwrap();
        assert_eq!((r.name.as_str(), r.number, r.format.as_str()), ("Viktualienmarkt", Some(7), "35mm"));
        assert_eq!((r.lens.as_str(), r.max_aperture), ("Yashica ML 50mm", Some(1.9)), "the lens the frames used");
        assert_eq!((r.film.kind.as_str(), r.film.iso), ("bw", Some(400)));
        assert_eq!((r.development.dilution.as_str(), r.development.push_pull, r.development.seconds), ("1+50", 1, Some(660)));
        assert_eq!(r.keywords, ["street", "rain"]);
        assert_eq!(r.frames.iter().map(|f| f.number).collect::<Vec<_>>(), [1, 2], "a blank frame is no exposure");
        let f = &r.frames[0];
        assert_eq!((f.image.as_str(), f.metering.len()), ("frames/01.jpg", 1));
        assert!(f.metering[0].ev > 12.0, "a reading at ISO 100 is brighter at the frame's ISO 400");
        assert!(f.gps.is_some());
        assert!(exposure_text(&r, f).contains("f/11"));
        assert_eq!(r.shutter_measurements.len(), 1);
    }

    #[test]
    fn a_lens_changed_during_the_roll_goes_on_its_frames_scans() {
        let json = NFR.replace(r#""number":2,"lensId":"b""#, r#""number":2,"lensId":"a""#);
        let r = roll_from(json.as_bytes(), "/x/roll.nfr.json").unwrap();
        let (one, two) = (r.frame(1).unwrap(), r.frame(2).unwrap());
        assert!(one.lens.is_empty(), "a frame taken with the roll's lens keeps the roll's");
        assert_eq!(two.lens, "Zoom");
        let lens_of = |f| notes_meta(&r, &Meta::default(), None, Some(f)).1.lens;
        assert_ne!(lens_of(one), lens_of(two));
        assert_eq!(lens_of(two), "Zoom");
    }

    #[test]
    fn negativicer_nfr_1_0_compensation_reads_as_on_a_camera_dial() {
        let comp = |json: &str| roll_from(json.as_bytes(), "/x/roll.nfr.json").unwrap().frame(1).unwrap().compensation_ev.unwrap();
        let old = NFR.replace(r#""specVersion":"1.3""#, r#""specVersion":"1.0""#).replace(r#""name":"Test""#, r#""name":"Negativicer""#);
        assert!(comp(NFR) < 0.0 && comp(&old) > 0.0, "Negativicer wrote 1.0 files with the opposite sign");
    }

    #[test]
    fn a_frames_filters_add_up() {
        let json = NFR
            .replace(r#""film":"#, r#""filters":[{"id":"nd","name":"ND8","factorEV":3},{"id":"y","name":"Yellow","factorEV":1}],"film":"#)
            .replace(r#""number":2,"lensId":"b""#, r#""number":2,"lensId":"b","filterIds":["nd","y","unknown"]"#);
        let r = roll_from(json.as_bytes(), "/x/roll.nfr.json").unwrap();
        assert_eq!(r.frame(2).unwrap().filter_ev, Some(4.0), "an unknown filter id is left out");
        assert_eq!(r.frame(1).unwrap().filter_ev, None);
    }

    #[test]
    fn an_nfr_file_of_an_unknown_major_version_is_refused() {
        let json = NFR.replace(r#""specVersion":"1.3""#, r#""specVersion":"2.0""#);
        let err = roll_from(json.as_bytes(), "/x/roll.nfr.json").unwrap_err();
        assert!(err.contains("2.0"), "{err}");
    }
}
