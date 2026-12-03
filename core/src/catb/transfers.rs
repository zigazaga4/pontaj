//! Trips the API does not have: how a driver got from where one regular trip ended to where the next one starts.
//!
//! The regular trips go Constanța ↔ Otopeni, so a driver's trips follow each other: he arrives somewhere and the next
//! trip leaves from there. When it does not, and the Otopeni/Bucharest end is involved, he made a drive nobody logged: an
//! empty car to Otopeni, or the way back from it with the car or as a passenger of another one. That drive counts as a
//! regular trip, so the app adds it (a [`TripKind::Transfer`]); the office can change its times and places or take it out.
//!
//! - He arrived in Constanța (or anywhere else) and the next trip leaves from Otopeni: the drive *ends* when that trip
//!   leaves and lasts [`CatbSettings::transfer_min`] before it, so the time that is left stays where he was, in Constanța.
//!   When the trip before it has no arrival (a private trip, the API gives none for those) it counts as ending when it
//!   left: the drive never starts before that.
//! - He arrived at Otopeni and the next trip leaves from Constanța or its county: the drive *starts* when he arrived (he
//!   does not wait at Otopeni) and lasts as long, but never past the next departure. A next trip that starts far away
//!   (Tulcea → Otopeni) is not a return: nothing is added, and the pause keeps its "loc diferit" remark. Without an
//!   arrival there is nothing to start from, so no way back is made up.
//!
//! Nothing is added when the next regular trip is not known, when the office decided something about the time between
//! the two trips, or when there is no room (the trips overlap). Across the turn of the month the trips just outside it
//! ([`Driver::before`], [`Driver::after`]) take part, and a drive belongs to the month in which it starts: two sheets
//! never count the same one.
//!
//! The day on which the driver really made the drive is not in the API, so every drive can be moved by whole days
//! ([`move_transfer`]) and moved back.
//!
//! A drive the tachograph explains is not made up. A driver who also drives category D cars goes to Otopeni with a Sprinter
//! (on the tachograph, left out of the API's trips for Categoria B) and comes back with a Vito: when the card shows him driving
//! in the hours before the trip from Otopeni (or after the arrival there, for the way back), that was the drive. It is listed as
//! a [`TripKind::Tachograph`] with the times of the card, counts nowhere here (the tachograph counts it) and cannot be moved.
//! The reports come days later, so this is decided again on every recompute: the made-up drive turns into the tachograph's
//! as soon as the report is in the app (see [`super::tachograph`]).

use chrono::{Datelike, Duration, NaiveDateTime};

use super::compute::{effective, recompute_driver};
use super::config::CatbSettings;
use super::model::*;
use super::places;
use crate::settings::Settings;
use crate::{Error, Result};

/// Where one regular trip of the driver starts and ends.
struct Leg {
    id: String,
    from: String,
    to: String,
    departure: NaiveDateTime,
    arrival: Option<NaiveDateTime>,
}

fn before_id(next: &str) -> String {
    format!("gen-pre-{next}")
}

fn after_id(prev: &str) -> String {
    format!("gen-ret-{prev}")
}

/// The regular trips around the month in order: those just before it, those of the sheet (as they count now, the ones the
/// office took out left out), those just after it.
fn sequence(driver: &Driver, cfg: &CatbSettings) -> Vec<Leg> {
    let outside = driver.before.iter().chain(&driver.after).filter_map(|trip| {
        let eff = effective(trip, cfg);
        if !eff.regular || trip.edit.removed {
            return None;
        }
        Some(Leg { id: trip.id.clone(), from: eff.from, to: eff.to, departure: eff.departure?, arrival: eff.arrival })
    });
    let inside = driver
        .trips
        .iter()
        .filter(|t| !t.generated && !t.edit.removed && t.eff.regular)
        .filter_map(|t| Some(Leg { id: t.id.clone(), from: t.eff.from.clone(), to: t.eff.to.clone(), departure: t.eff.departure?, arrival: t.eff.arrival }));
    let mut legs: Vec<Leg> = outside.chain(inside).collect();
    legs.sort_by(|a, b| (a.departure, &a.id).cmp(&(b.departure, &b.id)));
    legs
}

/// Has the office decided what the time between these two trips was (staționare or pauză, or the hours)?
fn decided(driver: &Driver, prev: &str, next: &str) -> bool {
    driver.pause_edits.iter().any(|e| e.prev == prev && e.next == next && (e.state != PauseState::Auto || e.hours.is_some()))
}

/// The drives the rules ask for in this month, with the times and places the rules give them.
fn wanted(driver: &Driver, year: i32, month: u32, cfg: &CatbSettings) -> Vec<Trip> {
    let length = Duration::minutes(i64::from(cfg.transfer_min.max(1)));
    let explain = Duration::hours(EXPLAIN_HOURS);
    let legs = sequence(driver, cfg);
    let mut out = Vec::new();
    for pair in legs.windows(2) {
        let (a, b) = (&pair[0], &pair[1]);
        if a.to.trim().is_empty() || b.from.trim().is_empty() || places::same_area(&a.to, &b.from, &cfg.extra_local_places) || decided(driver, &a.id, &b.id) {
            continue;
        }
        let (id, start, end) = if places::is_bucharest(&b.from) {
            // The drive to Otopeni ends when the trip leaves from there. It cannot start before the driver left the place he
            // was at: the arrival of the trip before it, or its departure when the API gives no arrival (a private trip).
            (before_id(&b.id), (b.departure - length).max(a.arrival.unwrap_or(a.departure)), b.departure)
        } else if places::is_bucharest(&a.to) && places::area(&b.from, &cfg.extra_local_places) == places::Area::Constanta {
            // "Came back": only toward Constanța and its county. A trip that starts far away (Tulcea → Otopeni) is not a return.
            // It starts when the driver arrived, so an unknown arrival leaves nothing to start from.
            let Some(arrived) = a.arrival else { continue };
            (after_id(&a.id), arrived, (arrived + length).min(b.departure))
        } else {
            continue;
        };
        if end <= start || (start.year(), start.month()) != (year, month) {
            continue;
        }
        // The tachograph shows him driving while the drive would be made (a Sprinter to Otopeni, a coach back): that was the
        // way, and it is counted there. It is listed for what it is, from the first to the last period of the card.
        let window = if places::is_bucharest(&b.from) {
            (b.departure - explain).max(a.arrival.unwrap_or(a.departure))..b.departure
        } else {
            start..(start + explain).min(b.departure)
        };
        if let Some((first, last)) = on_tachograph(driver, window) {
            let label = format!("pe tahograf ({}): {} → {}", driver.tachograph_name, a.to, b.from);
            let id = format!("tah-{}", id.trim_start_matches("gen-"));
            out.push(Trip { id, kind: TripKind::Tachograph, label, from: a.to.clone(), to: b.from.clone(), departure: first, arrival: Some(last), generated: true, ..Default::default() });
            continue;
        }
        let label = format!("deplasare adăugată de aplicație: {} → {}", a.to, b.from);
        out.push(Trip { id, kind: TripKind::Transfer, label, from: a.to.clone(), to: b.from.clone(), departure: start, arrival: Some(end), generated: true, ..Default::default() });
    }
    out
}

/// How far from the trip at Otopeni the tachograph is looked at: the Sprinter may arrive hours before the Vito leaves back.
const EXPLAIN_HOURS: i64 = 12;

/// The periods of the driver's tachograph that fall in `window`, from the start of the first to the end of the last.
fn on_tachograph(driver: &Driver, window: std::ops::Range<NaiveDateTime>) -> Option<(NaiveDateTime, NaiveDateTime)> {
    let inside: Vec<&TachographSpan> = driver.tachograph.iter().filter(|span| span.start < window.end && span.end > window.start).collect();
    Some((inside.iter().map(|span| span.start).min()?, inside.iter().map(|span| span.end).max()?))
}

/// Brings the generated trips of the driver in line with his real ones: adds the missing, drops the ones no longer needed,
/// refreshes the times and places the rules give. What the office changed on a generated trip stays (`edit`), and a
/// generated trip the office took out stays taken out. Call after the real trips have their `eff`.
pub(super) fn sync(driver: &mut Driver, year: i32, month: u32, settings: &Settings) {
    let cfg = &settings.catb;
    let wanted = if cfg.generate_transfers { wanted(driver, year, month, cfg) } else { Vec::new() };
    driver.trips.retain(|t| !t.generated || wanted.iter().any(|w| w.id == t.id));
    for fresh in wanted {
        match driver.trips.iter_mut().find(|t| t.generated && t.id == fresh.id) {
            Some(trip) => {
                // The rules' times, moved by the days the office moved the drive.
                let shift = Duration::days(i64::from(trip.moved_days));
                (trip.kind, trip.from, trip.to, trip.departure, trip.arrival, trip.label) = (fresh.kind, fresh.from, fresh.to, fresh.departure + shift, fresh.arrival.map(|a| a + shift), fresh.label);
            }
            None => driver.trips.push(fresh),
        }
    }
    for trip in driver.trips.iter_mut().filter(|t| t.generated) {
        trip.eff = effective(trip, cfg);
    }
}

/// The "◀ −1 zi" / "+1 zi ▶" / "↺ la loc" buttons of a drive made by the app: moves it by whole days (negative = earlier).
///
/// The API does not say on which day the driver really made the drive (the day before the trip, or the day after the last
/// one), so the office can put it where it was. The move is remembered in [`Trip::moved_days`], which [`sync`] applies again
/// whenever the rules give the drive new times, and what was typed on the drive moves with it. Moving it back by the same
/// number of days (what the revert button does) puts everything as it was. A drive is not moved out of the sheet's month:
/// the other month's sheet would not count it. The move changes the day the drive is listed on and the real time it was
/// made: a way back is still counted on the day of the way there in the Excel, like any other way back (see
/// `compute::same_outing`), so the way there and the way back never end up on two different days of the Excel.
pub fn move_transfer(mut driver: Driver, id: &str, days: i32, year: i32, month: u32, settings: &Settings) -> Result<Driver> {
    recompute_driver(&mut driver, year, month, settings);
    // A drive of the tachograph is where the card puts it: only the drives made up by the app can be moved.
    let Some(trip) = driver.trips.iter_mut().find(|t| t.generated && t.kind == TripKind::Transfer && t.id == id) else { return Err(Error::new("Nu găsesc deplasarea.")) };
    let shift = Duration::days(i64::from(days));
    let landing = trip.eff.departure.map(|d| d + shift);
    if landing.is_some_and(|d| (d.year(), d.month()) != (year, month)) {
        return Err(Error::new("Deplasarea ar ajunge într-o altă lună și nu ar mai fi numărată în foaia asta."));
    }
    trip.moved_days += days;
    trip.departure += shift;
    trip.arrival = trip.arrival.map(|a| a + shift);
    trip.edit.departure = trip.edit.departure.map(|d| d + shift);
    trip.edit.arrival = trip.edit.arrival.map(|a| a + shift);
    recompute_driver(&mut driver, year, month, settings);
    Ok(driver)
}

#[cfg(test)]
mod tests {
    use super::super::api::parse_time;
    use super::*;
    use chrono::NaiveDate;

    const OTOPENI: &str = "Aeroport Otopeni Bucuresti";

    fn trip(id: &str, from: &str, to: &str, departure: &str, arrival: &str) -> Trip {
        Trip { id: id.into(), kind: TripKind::Eco, from: from.into(), to: to.into(), departure: parse_time(departure).unwrap(), arrival: parse_time(arrival), ..Default::default() }
    }

    fn driver(trips: Vec<Trip>) -> Driver {
        Driver { id: 1, name: "TESTESCU ION".into(), trips, ..Default::default() }
    }

    fn run(driver: &mut Driver, month: u32) {
        recompute_driver(driver, 2026, month, &Settings::default());
    }

    fn generated(driver: &Driver) -> Vec<&Trip> {
        driver.trips.iter().filter(|t| t.generated).collect()
    }

    fn times(trip: &Trip) -> (String, String) {
        let at = |t: Option<NaiveDateTime>| t.map_or("-".into(), |t| t.format("%d.%m %H:%M").to_string());
        (at(trip.eff.departure), at(trip.eff.arrival))
    }

    /// The case that started it all: the last trip of October ends in Constanța, the first of November leaves from Otopeni.
    fn november() -> Driver {
        let mut d = driver(vec![trip("eco-2", OTOPENI, "Constanta", "2026-11-01 05:30", "2026-11-01 08:30")]);
        d.before = vec![trip("eco-1", OTOPENI, "Constanta", "2026-10-31 11:00", "2026-10-31 14:00")];
        d
    }

    #[test]
    fn the_empty_drive_to_otopeni_is_added_before_a_trip_that_leaves_from_otopeni() {
        let mut d = november();
        run(&mut d, 11);
        let made = generated(&d);
        assert_eq!(made.len(), 1);
        let drive = made[0];
        assert_eq!((drive.id.as_str(), drive.kind, drive.eff.from.as_str(), drive.eff.to.as_str()), ("gen-pre-eco-2", TripKind::Transfer, "Constanta", OTOPENI));
        assert_eq!(times(drive), ("01.11 02:30".into(), "01.11 05:30".into()), "3 hours, ending when the trip leaves Otopeni");
        assert!(drive.eff.regular && drive.eff.counts_hours);
        assert_eq!((drive.eff.minutes, drive.eff.price), (180, 120.0));
        // It is a trip of the day: two regular legs, six hours, 240 lei; the time in Constanța before it is a pauză.
        let day = &d.days[0];
        assert_eq!((day.legs, day.trip_min, day.station_min, day.pay_total), (2, 360, 0, 240.0));
        // The drive is work like the trips: the day is filled up to 8 hours around it (1 h before 01:30, 1 h after 08:30).
        assert_eq!((day.fill_before_min, day.fill_after_min, day.total_min), (60, 60, 480));
        assert!(day.alerts.iter().any(|a| a.code == "transfer" && a.level == Level::Info), "{:?}", day.alerts);
        assert!(d.trips.iter().position(|t| t.id == drive.id) < d.trips.iter().position(|t| t.id == "eco-2"), "sorted by departure");
    }

    fn private(id: &str, from: &str, to: &str, departure: &str) -> Trip {
        Trip { id: id.into(), kind: TripKind::Private, from: from.into(), to: to.into(), departure: parse_time(departure).unwrap(), ..Default::default() }
    }

    #[test]
    fn a_trip_before_without_an_arrival_does_not_stop_the_drive_to_otopeni() {
        // The case of Sunday 1 November: the last trip of October is a private one that leaves Otopeni at 23:55 and the API
        // gives no arrival; the next one leaves from Otopeni at 22:30 on the 1st.
        let mut d = driver(vec![trip("eco-119601", OTOPENI, "Constanta", "2026-11-01 22:30", "2026-11-02 01:30")]);
        d.before = vec![private("private-79853", OTOPENI, "Constanta", "2026-10-31 23:55")];
        run(&mut d, 11);
        let made = generated(&d);
        assert_eq!(made.len(), 1, "{:?}", d.trips.iter().map(|t| (&t.id, t.kind)).collect::<Vec<_>>());
        assert_eq!((made[0].id.as_str(), made[0].eff.from.as_str(), made[0].eff.to.as_str()), ("gen-pre-eco-119601", "Constanta", OTOPENI));
        assert_eq!(times(made[0]), ("01.11 19:30".into(), "01.11 22:30".into()));
        assert_eq!(d.days.iter().find(|r| r.date == NaiveDate::from_ymd_opt(2026, 11, 1)).map(|r| r.legs), Some(2));
    }

    #[test]
    fn the_drive_to_otopeni_is_shorter_when_the_trip_before_left_later_than_it_would_start() {
        // The trip before left at 21:00 the same day (no arrival known), the next one leaves from Otopeni at 22:30:
        // only an hour and a half, not the three hours.
        let mut d = driver(vec![private("private-1", OTOPENI, "Constanta", "2026-11-01 21:00"), trip("eco-2", OTOPENI, "Constanta", "2026-11-01 22:30", "2026-11-02 01:30")]);
        run(&mut d, 11);
        assert_eq!(times(generated(&d)[0]), ("01.11 21:00".into(), "01.11 22:30".into()), "never before the trip before left");
    }

    #[test]
    fn the_way_back_needs_the_arrival_of_the_trip_before() {
        let mut october = driver(vec![private("private-1", "Constanta", OTOPENI, "2026-10-31 20:00")]);
        october.after = vec![trip("eco-2", "Constanta", OTOPENI, "2026-11-01 08:00", "2026-11-01 11:00")];
        run(&mut october, 10);
        assert!(generated(&october).is_empty(), "when he arrived is not known, so when the way back started is not either");
    }

    #[test]
    fn a_drive_can_be_moved_by_days_and_put_back() {
        let id = "gen-pre-eco-2";
        let mut d = driver(vec![trip("eco-2", OTOPENI, "Constanta", "2026-11-03 05:30", "2026-11-03 08:30")]);
        d.before = vec![trip("eco-1", OTOPENI, "Constanta", "2026-11-01 11:00", "2026-11-01 14:00")];
        run(&mut d, 11);
        assert_eq!(times(generated(&d)[0]), ("03.11 02:30".into(), "03.11 05:30".into()));
        // The way to the airport goes the day before.
        let moved = move_transfer(d, id, -1, 2026, 11, &Settings::default()).unwrap();
        let drive = moved.trips.iter().find(|t| t.id == id).unwrap();
        assert_eq!((times(drive), drive.moved_days), (("02.11 02:30".into(), "02.11 05:30".into()), -1));
        // The day moves with it, and the trip from Otopeni that follows it is its way back: counted on the same day.
        let second = NaiveDate::from_ymd_opt(2026, 11, 2);
        assert!(moved.days.iter().any(|r| r.date == second && r.legs == 2), "{:?}", moved.days.iter().map(|r| (r.date, r.legs)).collect::<Vec<_>>());
        assert!(moved.days.iter().all(|r| r.date != NaiveDate::from_ymd_opt(2026, 11, 3) || r.legs == 0));
        // Recomputing keeps it where the office put it.
        let mut again = moved.clone();
        run(&mut again, 11);
        assert_eq!(again, moved);
        // And a second step, then the revert (the button moves back by what was moved).
        let two = move_transfer(moved, id, -1, 2026, 11, &Settings::default()).unwrap();
        assert_eq!(two.trips.iter().find(|t| t.id == id).unwrap().moved_days, -2);
        let back = move_transfer(two, id, 2, 2026, 11, &Settings::default()).unwrap();
        let drive = back.trips.iter().find(|t| t.id == id).unwrap();
        assert_eq!((times(drive), drive.moved_days), (("03.11 02:30".into(), "03.11 05:30".into()), 0));
        // One day later is possible too (the way back from the airport).
        let later = move_transfer(back, id, 1, 2026, 11, &Settings::default()).unwrap();
        assert_eq!(times(later.trips.iter().find(|t| t.id == id).unwrap()), ("04.11 02:30".into(), "04.11 05:30".into()));
    }

    #[test]
    fn a_way_back_moved_to_the_next_day_still_counts_on_the_day_of_the_way_there() {
        // Wednesday 4 November: Constanța → Otopeni 14:30–17:30. The way back is made by the app; the office moved it to
        // Thursday with "+1 zi", typed 03:30–07:30 (the driver slept at Otopeni) and chose "Pauză" for the 10 hours between.
        // The next trip is on the 7th. In the list the way back stays on Thursday, in the Excel it is on the day of the way
        // there, like any other way back.
        let mut d = driver(vec![
            trip("eco-1", "Constanta", OTOPENI, "2026-11-04 14:30", "2026-11-04 17:30"),
            trip("eco-2", "Constanta", OTOPENI, "2026-11-07 03:30", "2026-11-07 06:30"),
        ]);
        run(&mut d, 11);
        let id = "gen-ret-eco-1";
        assert_eq!(times(generated(&d)[0]), ("04.11 17:30".into(), "04.11 20:30".into()));
        let mut d = move_transfer(d, id, 1, 2026, 11, &Settings::default()).unwrap();
        let drive = d.trips.iter_mut().find(|t| t.id == id).unwrap();
        drive.edit.departure = parse_time("2026-11-05 03:30");
        drive.edit.arrival = parse_time("2026-11-05 07:30");
        d.pause_edits.push(PauseEdit { prev: "eco-1".into(), next: id.into(), state: PauseState::Off, ..Default::default() });
        run(&mut d, 11);
        let drive = d.trips.iter().find(|t| t.id == id).unwrap();
        assert_eq!((times(drive), drive.moved_days), (("05.11 03:30".into(), "05.11 07:30".into()), 1), "listed on the day it was moved to");
        assert_eq!((d.pauses[0].state, d.pauses[0].gap_min), (PauseState::Off, 600), "a pauză of 10 hours");
        let day = |d: u32| NaiveDate::from_ymd_opt(2026, 11, d).unwrap();
        assert_eq!(drive.eff.work_day, Some(day(4)), "counted on the day of the way there");
        let row = d.days.iter().find(|r| r.date == Some(day(4))).expect("the 4th has the whole outing");
        assert_eq!((row.legs, row.trip_min), (2, 180 + 240));
        // Nothing is left on the 5th (the pauză after the way back may give it an empty row).
        assert!(d.days.iter().filter(|r| r.date == Some(day(5))).all(|r| (r.trips, r.total_min) == (0, 0)), "{:?}", d.days.iter().map(|r| (r.date, r.legs, r.total_min)).collect::<Vec<_>>());
        // The pauză between the two (10 hours at Otopeni) belongs to the outing too.
        assert_eq!(d.pauses[0].day, Some(day(4)));
        // The way back is listed on Thursday: the Excel's line for the day must not be on a different one.
        assert_eq!(drive.eff.departure.map(|at| at.date()), Some(day(5)));
    }

    #[test]
    fn what_was_typed_on_a_drive_moves_with_it_and_a_move_out_of_the_month_is_refused() {
        let mut d = driver(vec![trip("eco-2", OTOPENI, "Constanta", "2026-11-03 05:30", "2026-11-03 08:30")]);
        d.before = vec![trip("eco-1", OTOPENI, "Constanta", "2026-11-01 11:00", "2026-11-01 14:00")];
        run(&mut d, 11);
        let id = "gen-pre-eco-2";
        d.trips.iter_mut().find(|t| t.id == id).unwrap().edit.departure = parse_time("2026-11-03 03:30");
        run(&mut d, 11);
        let moved = move_transfer(d, id, -2, 2026, 11, &Settings::default()).unwrap();
        let drive = moved.trips.iter().find(|t| t.id == id).unwrap();
        assert_eq!(drive.edit.departure, parse_time("2026-11-01 03:30"));
        assert_eq!(times(drive), ("01.11 03:30".into(), "01.11 05:30".into()), "typed start moved, the end follows the rules' shift");
        // Out of the month: refused, nothing changes.
        let before = moved.clone();
        let err = move_transfer(moved, id, -1, 2026, 11, &Settings::default()).unwrap_err().to_string();
        assert!(err.contains("altă lună"), "{err}");
        let unchanged = move_transfer(before.clone(), "eco-2", 1, 2026, 11, &Settings::default());
        assert!(unchanged.is_err(), "only drives made by the app can be moved");
    }

    #[test]
    fn the_way_back_is_added_after_a_trip_that_ended_at_otopeni_when_the_next_one_leaves_from_elsewhere() {
        // October 31: Constanța → Otopeni, arrives 23:00; November 1 the next trip leaves from Constanța.
        let mut october = driver(vec![trip("eco-1", "Constanta", OTOPENI, "2026-10-31 20:00", "2026-10-31 23:00")]);
        october.after = vec![trip("eco-2", "Constanta", OTOPENI, "2026-11-01 08:00", "2026-11-01 11:00")];
        run(&mut october, 10);
        let made = generated(&october);
        assert_eq!(made.len(), 1);
        assert_eq!((made[0].id.as_str(), made[0].eff.from.as_str(), made[0].eff.to.as_str()), ("gen-ret-eco-1", OTOPENI, "Constanta"));
        assert_eq!(times(made[0]), ("31.10 23:00".into(), "01.11 02:00".into()), "leaves as soon as he arrived, 3 hours");
        assert_eq!(october.days[0].legs, 2);
        assert_eq!(october.pauses.iter().map(|p| (p.kind, p.counted_min)).collect::<Vec<_>>(), [(PauseKind::Normal, 0)], "no waiting at Otopeni: he leaves as soon as he arrives");

        // November's sheet sees the same pair from the other side and adds nothing: the drive started in October.
        let mut november = driver(vec![trip("eco-2", "Constanta", OTOPENI, "2026-11-01 08:00", "2026-11-01 11:00")]);
        november.before = vec![trip("eco-1", "Constanta", OTOPENI, "2026-10-31 20:00", "2026-10-31 23:00")];
        run(&mut november, 11);
        assert!(generated(&november).is_empty(), "{:?}", generated(&november));
    }

    #[test]
    fn nothing_is_made_up_when_the_next_trip_is_not_known_or_there_is_no_history() {
        let mut d = driver(vec![trip("eco-1", "Constanta", OTOPENI, "2026-10-31 20:00", "2026-10-31 23:00")]);
        run(&mut d, 10);
        assert!(generated(&d).is_empty(), "he may still be at Otopeni: no way back is invented");
        let mut d = driver(vec![trip("eco-2", OTOPENI, "Constanta", "2026-11-01 05:30", "2026-11-01 08:30")]);
        run(&mut d, 11);
        assert!(generated(&d).is_empty(), "nothing is known about where he was before the first trip");
    }

    #[test]
    fn it_works_inside_the_month_and_never_past_the_next_departure_or_before_the_arrival() {
        // Arrives at Otopeni 08:00, the next trip leaves from Constanța at 10:00: only 2 hours of room.
        let mut d = driver(vec![trip("eco-1", "Constanta", OTOPENI, "2026-10-05 05:00", "2026-10-05 08:00"), trip("eco-2", "Constanta", OTOPENI, "2026-10-05 10:00", "2026-10-05 13:00")]);
        run(&mut d, 10);
        assert_eq!(times(generated(&d)[0]), ("05.10 08:00".into(), "05.10 10:00".into()));
        // Arrives in Constanța 14:00, leaves from Otopeni 16:00: the empty drive cannot start before he arrived.
        let mut d = driver(vec![trip("eco-1", OTOPENI, "Constanta", "2026-10-05 11:00", "2026-10-05 14:00"), trip("eco-2", OTOPENI, "Constanta", "2026-10-05 16:00", "2026-10-05 19:00")]);
        run(&mut d, 10);
        assert_eq!(times(generated(&d)[0]), ("05.10 14:00".into(), "05.10 16:00".into()));
        // Trips that overlap leave no room.
        let mut d = driver(vec![trip("eco-1", OTOPENI, "Constanta", "2026-10-05 11:00", "2026-10-05 14:00"), trip("eco-2", OTOPENI, "Constanta", "2026-10-05 13:00", "2026-10-05 16:00")]);
        run(&mut d, 10);
        assert!(generated(&d).is_empty());
    }

    #[test]
    fn a_trip_that_starts_far_away_is_not_a_return_but_the_drive_from_far_away_to_otopeni_is_added() {
        // Arrives at Otopeni, the next trip leaves from Tulcea: not a return to Constanța, nothing is added.
        let mut d = driver(vec![trip("eco-1", "Constanta", OTOPENI, "2026-10-05 05:00", "2026-10-05 08:00"), trip("eco-2", "Tulcea", OTOPENI, "2026-10-05 15:00", "2026-10-05 18:00")]);
        run(&mut d, 10);
        assert!(generated(&d).is_empty());
        assert!(d.pauses[0].alerts.iter().any(|a| a.code == "place_differs"), "the pause keeps its remark: {:?}", d.pauses[0].alerts);
        // Arrives in Tulcea, the next trip leaves from Otopeni: he drove the empty car from there.
        let mut d = driver(vec![trip("eco-1", OTOPENI, "Tulcea", "2026-10-05 05:00", "2026-10-05 08:00"), trip("eco-2", OTOPENI, "Constanta", "2026-10-05 15:00", "2026-10-05 18:00")]);
        run(&mut d, 10);
        let made = generated(&d);
        assert_eq!((made.len(), made[0].eff.from.as_str(), made[0].id.as_str()), (1, "Tulcea", "gen-pre-eco-2"));
        assert_eq!(times(made[0]), ("05.10 12:00".into(), "05.10 15:00".into()));
    }

    #[test]
    fn trips_that_follow_each_other_need_nothing() {
        let mut d = driver(vec![
            trip("eco-1", "Constanta", OTOPENI, "2026-10-05 05:00", "2026-10-05 08:00"),
            trip("eco-2", OTOPENI, "Constanta", "2026-10-05 10:00", "2026-10-05 13:00"),
            trip("eco-3", "Navodari", OTOPENI, "2026-10-06 05:00", "2026-10-06 08:00"),
        ]);
        run(&mut d, 10);
        assert!(generated(&d).is_empty(), "arriving in Constanța and leaving from Năvodari is the same side");
    }

    #[test]
    fn excursions_and_other_trips_in_between_do_not_break_the_chain() {
        let mut private = trip("private-2", "Constanta", "Kalambaka", "2026-10-06 06:00", "2026-10-09 18:00");
        private.kind = TripKind::Private;
        let mut d = driver(vec![
            trip("eco-1", OTOPENI, "Constanta", "2026-10-05 11:00", "2026-10-05 14:00"),
            private,
            trip("eco-3", "Constanta", OTOPENI, "2026-10-10 05:00", "2026-10-10 08:00"),
        ]);
        run(&mut d, 10);
        assert!(d.trips.iter().any(|t| t.id == "private-2" && t.eff.excursion));
        assert!(generated(&d).is_empty(), "{:?}", generated(&d));
    }

    #[test]
    fn what_the_office_changes_on_a_generated_trip_stays_and_a_removed_one_stays_removed() {
        let mut d = november();
        run(&mut d, 11);
        let id = "gen-pre-eco-2";
        let edit = |d: &mut Driver| d.trips.iter_mut().find(|t| t.id == id).unwrap().edit.clone();
        d.trips.iter_mut().find(|t| t.id == id).unwrap().edit.departure = parse_time("2026-11-01 03:30");
        d.trips.iter_mut().find(|t| t.id == id).unwrap().edit.from = Some("Mamaia".into());
        run(&mut d, 11);
        assert_eq!(times(generated(&d)[0]), ("01.11 03:30".into(), "01.11 05:30".into()));
        assert_eq!(d.days[0].trip_min, 120 + 180, "the edited length counts");

        // The API moves the real trip: the drive follows it, the office's own times stay.
        d.trips.iter_mut().find(|t| t.id == "eco-2").unwrap().departure = parse_time("2026-11-01 07:00").unwrap();
        d.trips.iter_mut().find(|t| t.id == "eco-2").unwrap().arrival = parse_time("2026-11-01 10:00");
        run(&mut d, 11);
        assert_eq!(edit(&mut d).departure, parse_time("2026-11-01 03:30"));
        assert_eq!(generated(&d)[0].eff.arrival, parse_time("2026-11-01 07:00"));

        // Taken out: it counts nowhere, and it does not come back on the next recompute.
        d.trips.iter_mut().find(|t| t.id == id).unwrap().edit.removed = true;
        run(&mut d, 11);
        run(&mut d, 11);
        assert_eq!(generated(&d).len(), 1);
        assert_eq!((d.days[0].legs, d.days[0].trip_min), (1, 180));
    }

    #[test]
    fn a_drive_that_is_no_longer_needed_disappears() {
        let mut d = november();
        run(&mut d, 11);
        assert_eq!(generated(&d).len(), 1);
        // The real trip now leaves from Constanța: nothing to explain.
        d.trips.iter_mut().find(|t| t.id == "eco-2").unwrap().edit.from = Some("Constanta".into());
        run(&mut d, 11);
        assert!(generated(&d).is_empty());
        // Idempotent: a recompute of a driver without changes changes nothing.
        let mut e = november();
        run(&mut e, 11);
        let once = e.clone();
        run(&mut e, 11);
        assert_eq!(e, once);
    }

    #[test]
    fn a_decision_of_the_office_about_the_time_between_the_trips_is_respected() {
        let mut d = november();
        d.pause_edits.push(PauseEdit { prev: "eco-1".into(), next: "eco-2".into(), state: PauseState::Stayed, ..Default::default() });
        run(&mut d, 11);
        assert!(generated(&d).is_empty());
        // A note alone decides nothing.
        d.pause_edits[0].state = PauseState::Auto;
        d.pause_edits[0].note = "foaia".into();
        run(&mut d, 11);
        assert_eq!(generated(&d).len(), 1);
    }

    fn span(start: &str, end: &str) -> TachographSpan {
        TachographSpan { start: parse_time(start).unwrap(), end: parse_time(end).unwrap() }
    }

    /// Baltă Ștefan, November: on the 3rd a pair with a Vito, on the 4th only the way back from Otopeni with a Vito at 20:30.
    /// He went there with a Sprinter (category D, on the tachograph: 14:28–18:32), which the trips of Categoria B do not have.
    fn balta() -> Driver {
        let mut d = driver(vec![
            trip("eco-1", "Constanta", OTOPENI, "2026-11-03 02:00", "2026-11-03 05:00"),
            trip("eco-2", OTOPENI, "Constanta", "2026-11-03 08:00", "2026-11-03 11:00"),
            trip("eco-3", OTOPENI, "Constanta", "2026-11-04 20:30", "2026-11-05 00:30"),
        ]);
        d.name = "BALTA STEFAN".into();
        d
    }

    #[test]
    fn a_drive_the_tachograph_shows_is_not_made_up_and_counts_nowhere() {
        let mut d = balta();
        run(&mut d, 11);
        assert_eq!(generated(&d).iter().map(|t| (t.id.as_str(), t.kind)).collect::<Vec<_>>(), [("gen-pre-eco-3", TripKind::Transfer)], "without the report: the drive to Otopeni is made up");
        assert_eq!(times(generated(&d)[0]), ("04.11 17:30".into(), "04.11 20:30".into()));
        let fourth = |d: &Driver| d.days.iter().find(|r| r.date == NaiveDate::from_ymd_opt(2026, 11, 4)).cloned().unwrap();
        assert_eq!((fourth(&d).legs, fourth(&d).trip_min), (2, 180 + 240));

        // The report of the tachograph comes in a week later: the Sprinter to Otopeni was the way there.
        d.tachograph = vec![span("2026-11-01 00:00", "2026-11-01 04:47"), span("2026-11-04 14:28", "2026-11-04 18:32")];
        d.tachograph_name = "BALTA IONEL-STEFAN".into();
        run(&mut d, 11);
        let made = generated(&d);
        assert_eq!(made.iter().map(|t| (t.id.as_str(), t.kind)).collect::<Vec<_>>(), [("tah-pre-eco-3", TripKind::Tachograph)], "the made-up drive is gone");
        let drive = made[0];
        assert_eq!(times(drive), ("04.11 14:28".into(), "04.11 18:32".into()), "the times of the card");
        assert_eq!((drive.eff.from.as_str(), drive.eff.to.as_str()), ("Constanta", OTOPENI));
        assert!(drive.eff.excursion && !drive.eff.counts_hours && !drive.eff.regular && drive.eff.price == 0.0, "{:?}", drive.eff);
        assert!(drive.label.contains("BALTA IONEL-STEFAN"), "{}", drive.label);
        // The 4th has only the way back with the Vito (and the hour added to it); the day says why.
        let day = fourth(&d);
        assert_eq!((day.legs, day.trip_min, day.pay_legs), (1, 240, 120.0));
        assert!(day.alerts.iter().any(|a| a.code == "on_tachograph" && a.text.contains("14:28–18:32") && a.text.contains("BALTA IONEL-STEFAN")), "{:?}", day.alerts);
        assert!(day.alerts.iter().all(|a| a.code != "transfer"));
        assert!(d.pauses.iter().all(|p| p.alerts.iter().all(|a| a.code != "excursion_done")), "it is not an excursion");
        // Only the drives made up by the app move by days.
        assert!(move_transfer(d.clone(), "tah-pre-eco-3", -1, 2026, 11, &Settings::default()).is_err());
        // Idempotent, and the report taken out brings the made-up drive back.
        let once = d.clone();
        run(&mut d, 11);
        assert_eq!(d, once);
        d.tachograph.clear();
        run(&mut d, 11);
        assert_eq!(generated(&d).iter().map(|t| t.kind).collect::<Vec<_>>(), [TripKind::Transfer]);
    }

    #[test]
    fn work_on_the_card_long_before_the_trip_from_otopeni_explains_nothing() {
        // On the card only at 02:00–03:00 on the 4th: 17 hours before the Vito leaves Otopeni, another job.
        let mut d = balta();
        d.tachograph = vec![span("2026-11-04 02:00", "2026-11-04 03:00")];
        run(&mut d, 11);
        assert_eq!(generated(&d).iter().map(|t| t.kind).collect::<Vec<_>>(), [TripKind::Transfer]);
    }

    #[test]
    fn the_way_back_from_otopeni_on_the_tachograph_is_not_made_up_either() {
        // To Otopeni with a Vito, back with a Sprinter (on the card 10:00–13:10), the next trip of Categoria B from Constanța.
        let mut d = driver(vec![trip("eco-1", "Constanta", OTOPENI, "2026-11-05 06:00", "2026-11-05 09:00"), trip("eco-2", "Constanta", OTOPENI, "2026-11-06 06:00", "2026-11-06 09:00")]);
        run(&mut d, 11);
        assert_eq!(generated(&d)[0].id, "gen-ret-eco-1");
        d.tachograph = vec![span("2026-11-05 10:00", "2026-11-05 13:10")];
        run(&mut d, 11);
        let made = generated(&d);
        assert_eq!(made.iter().map(|t| (t.id.as_str(), t.kind)).collect::<Vec<_>>(), [("tah-ret-eco-1", TripKind::Tachograph)]);
        assert_eq!(times(made[0]), ("05.11 10:00".into(), "05.11 13:10".into()));
        let day = d.days.iter().find(|r| r.date == NaiveDate::from_ymd_opt(2026, 11, 5)).unwrap();
        assert_eq!((day.legs, day.trip_min), (1, 180));
    }

    #[test]
    fn the_setting_turns_it_off_and_sets_the_length() {
        let mut off = Settings::default();
        off.catb.generate_transfers = false;
        let mut d = november();
        recompute_driver(&mut d, 2026, 11, &off);
        assert!(generated(&d).is_empty());

        let mut two_hours = Settings::default();
        two_hours.catb.transfer_min = 120;
        let mut d = november();
        recompute_driver(&mut d, 2026, 11, &two_hours);
        assert_eq!(times(generated(&d)[0]), ("01.11 03:30".into(), "01.11 05:30".into()));
    }
}
