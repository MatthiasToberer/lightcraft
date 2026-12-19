//! A roll of film, kept with the folder its scans are in ([`crate::FolderRecord::roll`]).
//!
//! The roll holds what the photographer noted while shooting (a shooting log, read from a roll
//! file such as a `.negativicer` package): the camera, lens, film and development of the whole
//! roll, and per frame its exposure, time and place. Each scan of the folder is paired with one
//! frame ([`Pairing`]), and the frame's notes go into the scan's metadata. What a pairing put
//! there is remembered per scan ([`Applied`]), so pairing again or taking the notes off changes
//! only those values and leaves what the user typed.
//!
//! The catalog only keeps the roll; reading roll files and pairing scans is the engine's.

use serde::{Deserialize, Serialize};

use crate::{Meta, PhotoId};

/// A roll of film and how its scans are paired with its frames.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct FilmRoll {
    /// The roll file the notes were read from (its frames' phone photos are read from it when
    /// shown; a moved file shows none).
    pub source: String,
    /// The roll's name (the roll file's folder name, or its number).
    pub name: String,
    /// The roll's number in the photographer's log.
    pub number: Option<u32>,
    /// The camera the roll was shot with, as noted (`Yashica FX-3`).
    pub camera: String,
    /// `35mm`, `120`, `4x5`, `8x10` or empty when not known.
    pub format: String,
    pub lens: String,
    pub focal_mm: Option<f32>,
    /// The lens's widest aperture (the smallest f-number).
    pub max_aperture: Option<f32>,
    pub film: RollFilm,
    pub development: Development,
    /// Keywords noted for the roll.
    pub keywords: Vec<String>,
    /// The frames, by frame number.
    pub frames: Vec<RollFrame>,
    /// The camera's shutter speeds as measured: (nominal, measured mean) in seconds.
    pub shutter_measurements: Vec<(f64, f64)>,
    pub pairing: Pairing,
    /// What the notes put into each paired scan.
    pub applied: Vec<Applied>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct RollFilm {
    pub brand: String,
    pub name: String,
    /// The box speed.
    pub iso: Option<u32>,
    /// `bw` (black-and-white negative), `color` (colour negative), `slide` or empty.
    pub kind: String,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Development {
    pub developer: String,
    /// `1+25`, `stock` or empty.
    pub dilution: String,
    pub seconds: Option<u32>,
    pub temperature_c: Option<f32>,
    /// Stops pushed (+) or pulled (−), −3 … 3.
    pub push_pull: i8,
    /// Zone System development: 1 for N+1, −1 for N−1, 0 for N.
    pub zone_development: i8,
}

/// One exposure on the roll.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct RollFrame {
    pub number: i64,
    /// When it was taken (ISO 8601 with its offset, as noted).
    pub taken: String,
    pub aperture: Option<f32>,
    pub shutter_seconds: Option<f64>,
    pub iso: Option<u32>,
    pub compensation_ev: Option<f32>,
    /// The light the filters on the lens took, in stops (`None`: no filter noted).
    pub filter_ev: Option<f32>,
    pub gps: Option<(f64, f64)>,
    /// Spot readings on the phone photo.
    pub metering: Vec<MeteringPoint>,
    /// The lens the frame was taken with, when the roll file names one per frame (empty: the roll's,
    /// [`FilmRoll::lens`]), and its focal length.
    pub lens: String,
    pub focal_mm: Option<f32>,
    /// The frame's phone photo inside the roll file (empty: none).
    pub image: String,
    /// The part of the phone photo the film frame covers: x, y, width, height, 0 … 1 from the top
    /// left (beyond 0 … 1 where the frame reaches past the photo). `None`: the whole photo.
    pub image_frame: Option<[f32; 4]>,
}

/// A spot reading: where on the phone photo (0 … 1 from the top left) and the zone it was placed in.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct MeteringPoint {
    pub x: f32,
    pub y: f32,
    pub zone: f32,
    pub ev: f32,
}

/// How a roll's scans are paired with its frames.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Pairing {
    pub mode: PairingMode,
    /// The frame of the first scan when pairing by order (`None`: the roll's first).
    pub first_frame: Option<i64>,
    /// Pair from the last scan back (a roll scanned from its end).
    pub reversed: bool,
    /// Write the measured shutter speed beside the nominal one.
    pub measured_shutter: bool,
    /// Scans paired by hand: (scan, frame or `None` for no frame). They win over the mode.
    pub manual: Vec<(PhotoId, Option<i64>)>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum PairingMode {
    /// By file number when one of them is a frame's number, else by order when there are as many
    /// scans as frames.
    #[default]
    Automatic,
    /// The number the file name ends in is the frame number.
    FileNumber,
    /// The scans in file-name order, from the first frame on.
    Order,
}

/// What a roll's notes put into one scan: the values before and the values set, field by field
/// (only the fields the notes set are meant; [`Meta`] carries them).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Applied {
    pub id: PhotoId,
    pub frame: i64,
    pub before: Box<Meta>,
    pub set: Box<Meta>,
    pub captured_before: Option<String>,
    pub captured_set: Option<String>,
}

impl FilmRoll {
    pub fn frame(&self, number: i64) -> Option<&RollFrame> {
        self.frames.iter().find(|f| f.number == number)
    }

    /// The frame scan `id` is paired with.
    pub fn frame_of(&self, id: PhotoId) -> Option<i64> {
        self.applied.iter().find(|a| a.id == id).map(|a| a.frame)
    }
}
