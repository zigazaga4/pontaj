//! Data of the "Categoria B" mode. Everything the API says (`Trip` base fields) is kept apart from what the
//! office changed (`TripEdit`, `PauseEdit`, `excluded_days`): a new download replaces the first and keeps the second.
//! The derived parts (`eff`, `pauses`, `days`, `totals`, `alerts`, `proposals`) are rebuilt by [`super::recompute`].

use std::collections::BTreeMap;

use chrono::{NaiveDate, NaiveDateTime};
use serde::{Deserialize, Serialize};

use crate::timesheet::DayInfo;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum TripKind {
    /// Regular timetable trip Constanța ↔ Otopeni.
    #[default]
    Eco,
    Private,
    Vip,
    /// Rented coach/minibus.
    Bus,
    /// Added by hand: the driver came back as a passenger (counts as a regular leg).
    Passenger,
    /// Made by the app: the drive (empty car, or as a passenger) that explains how the driver got from where one regular
    /// trip ended to where the next one starts (see [`super::transfers`]). Counts as a regular leg.
    Transfer,
    /// Made by the app instead of a [`TripKind::Transfer`] when the tachograph shows that the driver was driving then (a
    /// Sprinter to Otopeni, a Vito back): the drive is on the tachograph, so here it counts nowhere and only explains the way.
    Tachograph,
}

impl TripKind {
    pub fn from_api(code: &str) -> Self {
        match code.trim().to_lowercase().as_str() {
            "prv" | "private" => Self::Private,
            "vip" => Self::Vip,
            "bus" => Self::Bus,
            _ => Self::Eco,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Eco => "Eco",
            Self::Private => "Privată",
            Self::Vip => "VIP",
            Self::Bus => "Autocar",
            Self::Passenger => "Pasager",
            Self::Transfer => "Deplasare",
            Self::Tachograph => "Tahograf",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Level {
    #[default]
    Info,
    Warn,
    Alert,
}

/// A remark for the office, in plain Romanian. `code` lets the screen group or filter them.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Alert {
    pub code: String,
    pub level: Level,
    pub text: String,
}

impl Alert {
    pub fn new(code: &str, level: Level, text: impl Into<String>) -> Self {
        Self { code: code.into(), level, text: text.into() }
    }
}

/// What the office changed on a trip. Empty = the trip is as the API says.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct TripEdit {
    pub departure: Option<NaiveDateTime>,
    pub arrival: Option<NaiveDateTime>,
    pub from: Option<String>,
    pub to: Option<String>,
    /// Price typed by hand (a private trip whose destination is not in the list, or a corrected amount).
    pub price: Option<f64>,
    /// The trip does not count (not made, or wrongly assigned).
    pub removed: bool,
}

/// A trip as it counts after the office's changes.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Effective {
    pub departure: Option<NaiveDateTime>,
    pub arrival: Option<NaiveDateTime>,
    pub from: String,
    pub to: String,
    /// Known driving time (0 when the arrival is unknown).
    pub minutes: i32,
    /// A leg of the regular route: paid per leg and followed by waiting time.
    pub regular: bool,
    pub counts_hours: bool,
    /// Part of an excursion the office marked: it counts nowhere in Categoria B (the tachograph has it).
    pub excursion: bool,
    /// Estimated amount for this trip (leg price or exterior tariff).
    pub price: f64,
    /// Why the amount is what it is: "cursă", "exterior: Tulcea", "fără tarif"…
    pub price_note: String,
    /// The day the trip counts on in the pontaj: the day it leaves, except the way back of a trip to Bucharest/Otopeni
    /// (left at 14:30, arrived at 17:30, left again at 03:30 the next day: by the clock it is the next day, but the
    /// accountants write it on the day of the way there) and a trip that follows a staționare going over midnight. Both
    /// count on the day of the trip before them. Derived by [`super::recompute`].
    pub work_day: Option<NaiveDate>,
    /// The trip leaves first / arrives last among the trips that count on its work day: the only two trips the time added to
    /// the day can be put on (before its departure, after its arrival). Derived by [`super::pontaj::mark_day_edges`].
    pub opens_day: bool,
    pub closes_day: bool,
    /// Minutes added before this trip's departure / after its arrival (only on the first / last trip of the day): the time
    /// that counts and goes in the Excel is `departure − added_before_min` and `arrival + added_after_min`.
    pub added_before_min: i32,
    pub added_after_min: i32,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Trip {
    /// `trip.id` of the API (`eco-117599`); `manual-N` for trips added by hand.
    pub id: String,
    pub kind: TripKind,
    pub label: String,
    pub from: String,
    pub to: String,
    pub departure: NaiveDateTime,
    pub arrival: Option<NaiveDateTime>,
    pub return_at: Option<NaiveDateTime>,
    pub car: String,
    /// Make/model and passenger seats of the car, as the API gave them (shown next to the car; 0 seats = unknown).
    pub car_model: String,
    pub car_seats: i32,
    pub car_category: String,
    pub passengers: i32,
    pub manual: bool,
    /// Made by the app, not read from the API ([`TripKind::Transfer`]): rebuilt on every recompute, the office's edits on it stay.
    pub generated: bool,
    /// Whole days the office moved a generated drive from where the rules put it (negative = earlier). The rules keep their
    /// own times up to date on every recompute, and this shift is added to them (see [`super::transfers::move_transfer`]).
    pub moved_days: i32,
    pub edit: TripEdit,
    pub eff: Effective,
}

/// What the office decided about the time between two regular trips: a *staționare* (waiting at Otopeni, it counts) or
/// a *pauză* (the driver is at home, it counts nothing). Without a decision the rules choose by where he waits.
/// (Months saved with the older choices keep opening: "passenger" and "excursion" are read as a pause.)
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum PauseState {
    /// Nothing decided: the rules choose (see [`PauseKind`]).
    #[default]
    Auto,
    /// Staționare: the whole pause is waiting time.
    Stayed,
    /// Pauză: no waiting time.
    #[serde(alias = "passenger", alias = "excursion")]
    Off,
}

/// The kinds of leave the office can pick for a day without any trip: (code of the timesheet, name). Same codes as the
/// columns of the monthly timesheet (`CO`, `CM`, `CP`, `CFP`, `CC`, `CIM`).
pub const LEAVE_TYPES: [(&str, &str); 6] = [
    ("CO", "Concediu de odihnă"),
    ("CM", "Concediu medical"),
    ("CP", "Concediu parental"),
    ("CFP", "Concediu fără plată"),
    ("CC", "Concediu maternal"),
    ("CIM", "Contract individual de muncă"),
];

/// Name of a leave code ("CO" → "Concediu de odihnă"); the code itself when it is not known.
pub fn leave_name(code: &str) -> &str {
    LEAVE_TYPES.iter().find(|(c, _)| *c == code).map_or(code, |(_, name)| name)
}

/// What the office typed for the time added to one day (minutes). A side left empty keeps what the rules give it; `0` adds
/// nothing on that side.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct FillEdit {
    pub before: Option<i32>,
    pub after: Option<i32>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct PauseEdit {
    /// Ids of the trips before and after the pause.
    pub prev: String,
    pub next: String,
    pub state: PauseState,
    /// Waiting time typed by hand, in hours (half hours or minutes allowed).
    pub hours: Option<f64>,
    pub note: String,
    /// Only read from months saved by 0.3.11–0.3.12, which chose a leave for a whole pause: the next recompute turns it
    /// into a leave on each free working day of the pause (see [`Driver::leaves`]) and clears it.
    pub leave: Option<String>,
}

/// What the rules make of the time between two regular trips, before any decision of the office.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum PauseKind {
    /// Staționare: he waits at Otopeni (Bucharest side) for less than the long limit: counted as waiting.
    #[default]
    Normal,
    /// Pauză: he is at home (Constanța and the county), or the break is longer than the long limit, or an excursion lies
    /// inside it: counts nothing. The office can still mark it as a staționare.
    #[serde(alias = "confirm")]
    Rest,
    /// The next trip starts before the previous one ends.
    Overlap,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Pause {
    pub prev: String,
    pub next: String,
    /// Where he arrived / where the next trip starts.
    pub place_from: String,
    pub place_to: String,
    pub start: Option<NaiveDateTime>,
    pub end: Option<NaiveDateTime>,
    /// The day its minutes count on: the day the trip before it counts on when it is a staționare of the same shift (see
    /// [`Effective::work_day`]), else the day it starts.
    pub day: Option<NaiveDate>,
    /// The trip before the pause went to Bucharest/Otopeni and the one after it comes back from there (and no excursion lies
    /// between them): the way back always counts on the day of the way there, whatever the wait between them was. Not when
    /// the office moved one of them (a drive made by the app) to another day: it stays where it was put.
    pub round_trip: bool,
    pub gap_min: i32,
    /// Minutes of the pause spent on other trips (private, charter): they count as trip hours, not as waiting.
    pub busy_min: i32,
    pub kind: PauseKind,
    pub state: PauseState,
    pub hours_override: Option<f64>,
    pub note: String,
    /// Minutes that count as waiting (in the amount and in the staționare column, not in the work hours).
    pub counted_min: i32,
    /// Added to the estimate for the waiting beyond the included time.
    pub extra_pay: f64,
    pub alerts: Vec<Alert>,
}

/// One day of one driver.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct DayRow {
    pub date: Option<NaiveDate>,
    pub trips: i32,
    /// Regular legs made that day (what the 240 lei per pair is made of).
    pub legs: i32,
    pub trip_min: i32,
    /// Waiting between two trips (the staționare). Shown and paid by its own rule, but NOT part of `total_min`: waiting is
    /// not work time.
    pub station_min: i32,
    /// Time added to bring the day up to the hours of a full day: before the first departure and after the last arrival
    /// (see [`FillEdit`]). Part of `total_min`.
    pub fill_before_min: i32,
    pub fill_after_min: i32,
    pub fill_min: i32,
    /// The office typed one of the two values.
    pub fill_manual: bool,
    /// The hours of the day: time on the trips + the time added (no waiting) + the adjustment.
    pub total_min: i32,
    /// What the day was brought to by hand ([`Driver::set_hours`]) minus what the rules gave it (trips + time added): positive adds time, negative
    /// takes it away. Part of `total_min`; 0 on a day nobody adjusted.
    pub adjust_min: i32,
    /// The day counts the hours typed for it ([`Driver::set_hours`]), not the ones the rules make of its trips.
    pub adjusted: bool,
    pub pay_legs: f64,
    pub pay_exterior: f64,
    pub pay_station: f64,
    pub pay_total: f64,
    /// Taken out of the pontaj by the office (it stays on screen, but counts nowhere).
    pub excluded: bool,
    /// The day is a leave the office chose (a day without any trip): the code of the kind of leave.
    pub leave: Option<String>,
    pub alerts: Vec<Alert>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Totals {
    pub days: i32,
    pub legs: i32,
    pub trip_min: i32,
    /// Waiting between trips: shown, paid by its own rule, not part of `total_min`.
    pub station_min: i32,
    /// Time added to the days to bring them up to a full day (part of `total_min`).
    pub fill_min: i32,
    /// The adjustments of the days brought to the hours typed for them (part of `total_min`, can be negative).
    pub adjust_min: i32,
    /// Time on the trips + the time added + the adjustments (no waiting).
    pub total_min: i32,
    pub pay_legs: f64,
    pub pay_exterior: f64,
    pub pay_station: f64,
    pub pay_total: f64,
    /// Minutes above the monthly ceiling (0 when within it).
    pub over_min: i32,
    /// Days of leave in the month, per code of leave.
    pub leave_days: BTreeMap<String, i32>,
}

/// A day of leave on which the driver has a trip: the leave was chosen (or planned in advance) and then the API brought a trip
/// for the same day. The office says whether he worked that day (the leave goes, the trips count) or not (the trips are taken
/// out of the pontaj, the leave counts). Derived by [`super::recompute`] from [`Driver::leaves`].
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct LeaveConflict {
    pub date: Option<NaiveDate>,
    /// The kind of leave of the day ([`LEAVE_TYPES`]).
    pub code: String,
    /// Ids of the trips that take the day (those the office has not taken out).
    pub trips: Vec<String>,
}

/// A way to bring a driver under the monthly ceiling: take the whole day `date` out of the pontaj. Only a suggestion: the
/// office applies it or not.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Proposal {
    pub date: NaiveDate,
    /// Minutes taken out and the amount that goes with them.
    pub minutes: i32,
    pub pay: f64,
    pub text: String,
}

/// What a day of a week is for the weekly checks, as the pontaj shows it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum WeekDayState {
    /// No work in the pontaj (a leave day is one of these).
    #[default]
    Free,
    /// Has hours in the pontaj: the office can turn it into a free day (take it out of the pontaj).
    Worked,
    /// Only an excursion, which is on the tachograph: the driver worked, but the day has no hours here to take out.
    Tachograph,
    /// Had work, and the office took the day out of the pontaj: it is free now (and can be put back).
    Out,
}

/// One day of a [`Week`].
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct WeekDay {
    pub date: Option<NaiveDate>,
    pub state: WeekDayState,
    /// Time on trips that day (0 unless [`WeekDayState::Worked`] or [`WeekDayState::Out`]).
    pub trip_min: i32,
    /// The leave the office chose for a free day (code), if any.
    pub leave: Option<String>,
}

/// Seven days counted from the 1st of the month (the last one of the month may be shorter): the unit of the two weekly
/// checks, see [`super::weeks`].
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Week {
    pub from: Option<NaiveDate>,
    pub to: Option<NaiveDate>,
    pub days: Vec<WeekDay>,
    /// Time on trips in the week, days taken out of the pontaj left out.
    pub active_min: i32,
    /// Days without work (free, or taken out of the pontaj).
    pub free_count: i32,
    /// All seven days (the free-day check only applies to those).
    pub full: bool,
    /// The limits the week was checked against (0 = that check is off).
    pub limit_active_min: i32,
    pub need_free_days: i32,
    pub too_long: bool,
    pub few_free: bool,
}

/// A period the tachograph card shows as work (from its start to its end, as the report joins the activities).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TachographSpan {
    pub start: NaiveDateTime,
    pub end: NaiveDateTime,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Driver {
    pub id: i64,
    pub name: String,
    /// Sorted by (effective) departure.
    pub trips: Vec<Trip>,
    pub pause_edits: Vec<PauseEdit>,
    pub excluded_days: Vec<NaiveDate>,
    /// Days the office marked as leave: date → code of the kind of leave ([`LEAVE_TYPES`]). Only a day without any trip
    /// ([`Driver::free_days`]) counts as leave; if a trip shows up on it later, the leave stays here but counts nowhere.
    pub leaves: BTreeMap<NaiveDate, String>,
    /// Ids of the planned leaves ([`crate::leave::LeavePlan`]) already put in [`Driver::leaves`], so each plan is applied once:
    /// a leave the office took off a day does not come back from the plan.
    pub applied_leaves: Vec<String>,
    /// The time the office typed for the days brought up to a full day: date → [`FillEdit`].
    pub fills: BTreeMap<NaiveDate, FillEdit>,
    /// Days whose hours were fixed by hand, in minutes (date → minutes): the day counts exactly these, whatever its trips,
    /// waiting and time added make. This is how the hours of an Excel file that was changed outside the app are brought back
    /// into the app (see [`super::reconcile`]). A day taken out of the pontaj or marked as leave ignores it.
    pub set_hours: BTreeMap<NaiveDate, i32>,
    /// The driver's trips just before and just after the month (from the days around it that the download asks for):
    /// not part of this sheet, they only tell where he was when the month began and where he went when it ended, so the
    /// trips between months can be explained (see [`super::transfers`]). Replaced by every download.
    pub before: Vec<Trip>,
    pub after: Vec<Trip>,
    /// When the tachograph shows him driving (the same person on the tachograph reports of the month and of the months beside
    /// it, see [`super::tachograph`]), and his name there. Brought in again every time the month is opened or downloaded, so
    /// reports read days later still explain the drives between his trips (see [`super::transfers`]).
    pub tachograph: Vec<TachographSpan>,
    pub tachograph_name: String,
    // --- derived ---
    /// The days of the month on which the driver has no trip at all (weekends and holidays included): the days that can
    /// be marked as leave.
    pub free_days: Vec<NaiveDate>,
    /// Leave days on which a trip arrived (see [`LeaveConflict`]); empty when every leave day is free.
    pub leave_conflicts: Vec<LeaveConflict>,
    pub pauses: Vec<Pause>,
    pub days: Vec<DayRow>,
    /// The weekly checks (time on trips, days without work), one per block of 7 days.
    pub weeks: Vec<Week>,
    /// A new employee: he has no trip at all in the three months before this one (see [`super::newcomers`]). His norm this
    /// month starts on [`Driver::started`].
    pub new_hire: bool,
    /// The day a new employee started: the first day of the month he worked. The days before it are not his (not in his norm,
    /// grey in the pontaj). `None` for everybody else.
    pub started: Option<NaiveDate>,
    /// His monthly ceiling, in minutes: [`Sheet::cap_min`] unless the office set one for him (see [`super::limits`]); for a new
    /// employee without a ceiling of his own, 8 h × the Mon–Fri days from [`Driver::started`] to the end of the month.
    pub cap_min: Option<i32>,
    pub totals: Totals,
    pub alerts: Vec<Alert>,
    pub proposals: Vec<Proposal>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Sheet {
    pub year: i32,
    pub month: u32,
    /// When the trips were last downloaded.
    pub fetched_at: Option<String>,
    pub days: Vec<DayInfo>,
    /// Mon–Fri days of the month, holidays included.
    pub weekdays: u32,
    /// Monthly ceiling: 8 hours × `weekdays`, in minutes.
    pub cap_min: i32,
    pub drivers: Vec<Driver>,
    /// Drivers the office took out of the pontaj (see [`super::hidden`]): what the sheet knew about them, kept apart so that
    /// adding one back loses nothing. They are in no total and in no file.
    pub removed_drivers: Vec<Driver>,
    /// Remarks from the last download (trips that changed or disappeared in the API).
    pub notices: Vec<String>,
    /// Who drove in the three months before this one, as the API said at the last check (see [`super::newcomers`]); `None` until
    /// the first check: then nobody is taken for a new employee.
    pub known_before: Option<KnownBefore>,
}

/// The answer of the check for new employees: the ids of the drivers with at least one trip from `from` to `to`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct KnownBefore {
    pub from: Option<NaiveDate>,
    pub to: Option<NaiveDate>,
    pub checked_at: String,
    pub ids: Vec<i64>,
}
