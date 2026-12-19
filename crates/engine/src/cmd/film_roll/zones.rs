//! The Zone System on a film roll's frames: where the photographer placed each spot reading, where
//! the exposure set on the camera put it, and what the readings ask for.
//!
//! A spot reading is a meter's EV at the frame's ISO ([`MeteringPoint::ev`]) and the zone it was
//! placed in. A meter reading falls in Zone V when exposed as metered, and each stop more or less
//! light is a zone up or down: with exposure EV `E` set on the camera, a reading of `ev` falls in
//! zone `5 + ev − E`. Placing the darkest-placed reading sets the exposure (expose for the
//! shadows); where the brightest-placed one then falls says the development (develop for the
//! highlights): a highlight that would fall a zone too high asks for N−1, a zone too low for N+1.
//!
//! On the scan, the zone of a reading's spot is the lightness of the converted picture there
//! ([`lightcraft_pipeline::visualize::zone_of`]); the photo's spot is found through the part of the
//! phone photo the film frame covers ([`RollFrame::image_frame`]).

use lightcraft_catalog::film_roll::{FilmRoll, MeteringPoint, RollFrame};

/// Where on the film frame (0 … 1 from the top left) a reading on the phone photo lies; `None`
/// when it is outside the frame.
pub fn on_frame(f: &RollFrame, m: &MeteringPoint) -> Option<[f32; 2]> {
    let [x, y, w, h] = f.image_frame.unwrap_or([0.0, 0.0, 1.0, 1.0]);
    let p = [(m.x - x) / w, (m.y - y) / h];
    p.iter().all(|v| (0.0..=1.0).contains(v)).then_some(p)
}

/// The exposure set on the camera for the frame, as EV at its ISO (`log2(N² / t)` plus the stops
/// its filters took, as NFR 4.4 counts it), with the measured shutter speed when the roll's pairing
/// asks for it. A time for an exposure EV goes back through [`shutter_for`] without the filters.
pub fn exposure_ev(roll: &FilmRoll, f: &RollFrame) -> Option<f32> {
    let n = f.aperture?;
    let t = f.shutter_seconds?;
    let t = if roll.pairing.measured_shutter { super::measured(roll, t).unwrap_or(t) } else { t };
    Some(((f64::from(n) * f64::from(n)) / t).log2() as f32 + f.filter_ev.unwrap_or(0.0))
}

/// The zone reading `m` fell in with exposure `ev` (any number: below 0 or above X is off the scale).
pub fn zone_at(m: &MeteringPoint, ev: f32) -> Option<f32> {
    m.ev.is_finite().then_some(5.0 + m.ev - ev)
}

/// What a frame's readings ask for.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ZonePlan {
    /// The exposure (EV at the frame's ISO) that puts the darkest-placed reading in its zone.
    pub exposure_ev: f32,
    /// The reading the exposure is set by (the darkest-placed).
    pub shadow: MeteringPoint,
    /// The brightest-placed reading (when it isn't the shadow) and the zone that exposure puts it in.
    pub highlight: Option<(MeteringPoint, f32)>,
    /// The development the highlight asks for: N + this (−1: N−1).
    pub development: i8,
}

/// What the frame's readings ask for; `None` without a reading that has a value.
pub fn plan(f: &RollFrame) -> Option<ZonePlan> {
    let readings: Vec<&MeteringPoint> = f.metering.iter().filter(|m| m.ev.is_finite() && m.zone.is_finite()).collect();
    let shadow = **readings.iter().min_by(|a, b| a.zone.total_cmp(&b.zone))?;
    let exposure_ev = shadow.ev + (5.0 - shadow.zone);
    let high = **readings.iter().max_by(|a, b| a.zone.total_cmp(&b.zone))?;
    let highlight = (high.zone > shadow.zone).then_some((high, 5.0 + high.ev - exposure_ev));
    let development = highlight.map(|(m, falls)| (m.zone - falls).round().clamp(-3.0, 3.0) as i8).unwrap_or(0);
    Some(ZonePlan { exposure_ev, shadow, highlight, development })
}

/// The shutter speed (seconds) that gives exposure `ev` at f-number `n`.
pub fn shutter_for(ev: f32, n: f32) -> f64 {
    f64::from(n) * f64::from(n) / 2f64.powf(f64::from(ev))
}

/// A shutter speed as cameras mark it: `1/125s`, `2s`.
pub fn shutter_text(t: f64) -> String {
    super::seconds_text(t)
}

/// A zone as the Zone System writes it (5 → `V`); a fraction rounded to the nearest zone, off the
/// scale as `<0` or `>X`.
pub fn roman(zone: f32) -> String {
    const R: [&str; 11] = ["0", "I", "II", "III", "IV", "V", "VI", "VII", "VIII", "IX", "X"];
    let z = zone.round();
    if z < 0.0 {
        "<0".into()
    } else if z > 10.0 {
        ">X".into()
    } else {
        R[z as usize].into()
    }
}

/// A development as the Zone System writes it: `N`, `N+1`, `N−2`.
pub fn development_text(n: i8) -> String {
    match n {
        0 => "N".into(),
        n if n > 0 => format!("N+{n}"),
        n => format!("N\u{2212}{}", -n),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn reading(zone: f32, ev: f32) -> MeteringPoint {
        MeteringPoint { x: 0.5, y: 0.5, zone, ev }
    }

    #[test]
    fn the_shadow_sets_the_exposure_and_the_highlight_the_development() {
        // shadow placed in III reads EV 9: expose two stops less than metered, EV 11
        let f = RollFrame { metering: vec![reading(3.0, 9.0), reading(7.0, 14.0)], ..Default::default() };
        let p = plan(&f).unwrap();
        assert_eq!(p.exposure_ev, 11.0);
        // the highlight reads EV 14: at EV 11 it falls in VIII, a zone above VII: N−1
        assert_eq!(p.highlight.map(|(_, z)| z), Some(8.0));
        assert_eq!((p.development, development_text(p.development)), (-1, "N\u{2212}1".to_string()));
        assert_eq!(zone_at(&f.metering[1], 11.0), Some(8.0));
    }

    #[test]
    fn one_reading_asks_for_normal_development() {
        let f = RollFrame { metering: vec![reading(5.0, 12.0)], ..Default::default() };
        let p = plan(&f).unwrap();
        assert_eq!((p.exposure_ev, p.highlight, p.development), (12.0, None, 0));
        assert!(plan(&RollFrame::default()).is_none());
    }

    #[test]
    fn the_exposure_set_is_ev_at_the_frames_iso() {
        let roll = FilmRoll::default();
        let f = RollFrame { aperture: Some(8.0), shutter_seconds: Some(1.0 / 250.0), ..Default::default() };
        assert!((exposure_ev(&roll, &f).unwrap() - 13.97).abs() < 0.01);
        assert!((shutter_for(13.97, 8.0) - 0.004).abs() < 1e-4);
        assert_eq!(shutter_text(1.0 / 125.0), "1/125s");
    }

    #[test]
    fn a_filter_on_the_lens_counts_as_less_light() {
        // an ND8 at f/8 and 1/30 lets in what 1/250 does without it
        let f = RollFrame { aperture: Some(8.0), shutter_seconds: Some(1.0 / 31.25), filter_ev: Some(3.0), ..Default::default() };
        assert!((exposure_ev(&FilmRoll::default(), &f).unwrap() - 13.97).abs() < 0.01);
    }

    #[test]
    fn a_reading_maps_onto_the_film_frame() {
        let mut f = RollFrame::default();
        let m = MeteringPoint { x: 0.5, y: 0.25, ..Default::default() };
        assert_eq!(on_frame(&f, &m), Some([0.5, 0.25]));
        f.image_frame = Some([0.25, 0.0, 0.5, 0.5]);
        assert_eq!(on_frame(&f, &m), Some([0.5, 0.5]));
        f.image_frame = Some([0.6, 0.0, 0.4, 1.0]);
        assert_eq!(on_frame(&f, &m), None);
    }

    #[test]
    fn zones_are_written_in_roman_numerals() {
        assert_eq!([roman(0.0), roman(5.2), roman(9.6), roman(-0.7), roman(11.0)], ["0", "V", "X", "<0", ">X"]);
    }
}
