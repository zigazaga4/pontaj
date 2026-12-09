//! One Excel file for everybody: the tachograph drivers (the truck drivers among them), the drivers of Categoria B and the office,
//! garage and city staff, on one *foaie colectivă* in alphabetical order like the payroll file. The colour of a name says where
//! the person comes from: yellow for the tachograph, green for the truck drivers, white for everybody else.
//!
//! - The first sheet ("Pontaj MM.YYYY") has everybody, one norm for the month (working days × hours per day); Categoria B keeps its
//!   own ceiling (see `Employee::norm_hours`), as in its own file, and its hours stay formulas over the sheets that come after.
//! - "Verificare" (what the tachograph shows next to what was written) follows when a tachograph month is part of the file.
//! - "Sinteză", "Pontaj zilnic", "Detaliu" and "Avertizări" follow when a Categoria B month is part of it.
//!
//! A person who is on two of the lists is written once (the tachograph first, then Categoria B, then the staff list) and the
//! warnings of the file say so. A driver of the tachograph who also drove on Categoria B (the category D trips are on the
//! tachograph, the small cars in the API) keeps one row with both, also when the API writes his name shorter (see
//! [`find_person`]): the hours of a day are the sum. The start and end times read from the tachograph are yellow (for everybody on
//! the tachograph); the hours of the day, and the times of Categoria B, keep the colour of the day (white, green on weekends).

use std::collections::HashMap;
use std::path::Path;

use rust_xlsxwriter::Workbook;
use serde::Serialize;

use crate::calendar;
use crate::catb::{self, excel::Book};
use crate::excel::{build_audit, pontaj_sheet, xlsx_err};
use crate::settings::Settings;
use crate::rules::compute_totals;
use crate::people;
use crate::timesheet::{self, display_name, DayEntry, Employee, Group, Interval, TimeNote, Timesheet};
use crate::{Error, Result};

/// What goes into the file of a month.
pub struct Parts<'a> {
    pub year: i32,
    pub month: u32,
    /// The tachograph month on the screen; ignored (with a warning) when it is another month.
    pub tachograph: Option<&'a Timesheet>,
    /// The Categoria B month, as the screen shows it.
    pub catb: Option<&'a catb::Sheet>,
    /// The office, garage and city staff of the month (see [`crate::roster::open_employees`]).
    pub staff: Vec<Employee>,
}

impl Parts<'_> {
    fn tachograph_of_the_month(&self) -> Option<&Timesheet> {
        self.tachograph.filter(|t| (t.year, t.month) == (self.year, self.month))
    }
}

/// The people of the first sheet; for each one, the position of the driver in the Categoria B sheets (when he is one) and the
/// names he has in the lists he comes from.
struct Assembled {
    sheet: Timesheet,
    catb_at: Vec<Option<usize>>,
    origins: Vec<Vec<Origin>>,
}

/// A name as one list writes it.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Origin {
    pub name: String,
    pub group: Group,
}

/// A row of the first sheet: the name it has in the file and the names it was put together from (more than one when a person is
/// on several lists, written the same, found alike or linked by the office).
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Row {
    pub name: String,
    pub origins: Vec<Origin>,
}

/// Who is on the first sheet of the month and where each row comes from (no Excel is written).
pub fn rows(parts: &Parts, settings: &Settings) -> Vec<Row> {
    let book = parts.catb.map(|sheet| Book::new(sheet, settings));
    let Assembled { sheet, origins, .. } = assemble(parts, settings, book.as_ref());
    sheet.employees.into_iter().zip(origins).map(|(employee, origins)| Row { name: employee.name, origins }).collect()
}

/// Two rows that could be one person written differently: a name of each has the same family name ([`people::alike`]). Two rows
/// that both come from the tachograph are left out: two cards are two people.
pub fn alike_rows(rows: &[Row]) -> Vec<(Origin, Origin)> {
    let from_card = |row: &Row| row.origins.iter().any(|o| o.group.is_tachograph());
    let mut pairs = Vec::new();
    for (i, a) in rows.iter().enumerate() {
        for b in &rows[i + 1..] {
            if from_card(a) && from_card(b) {
                continue;
            }
            let pair = a.origins.iter().flat_map(|x| b.origins.iter().map(move |y| (x, y))).find(|(x, y)| people::alike(&x.name, &y.name));
            if let Some((x, y)) = pair {
                pairs.push((x.clone(), y.clone()));
            }
        }
    }
    pairs
}

fn assemble(parts: &Parts, settings: &Settings, book: Option<&Book>) -> Assembled {
    let tachograph = parts.tachograph_of_the_month();
    let mut warnings: Vec<String> = Vec::new();
    if let Some(other) = parts.tachograph.filter(|t| (t.year, t.month) != (parts.year, parts.month)) {
        warnings.push(format!(
            "Tahograful încărcat este pe {:02}.{}: nu intră în pontajul lunii {:02}.{}.",
            other.month, other.year, parts.month, parts.year
        ));
    }

    let working_days = calendar::working_days(parts.year, parts.month);
    let norm_hours = working_days as i32 * settings.hours_per_day;
    // Names written the same, or linked by the office as one person, are one row (see [`people::key`]).
    let links = &settings.same_people;
    let mut people: Vec<(Employee, Option<usize>, Vec<Origin>)> = Vec::new();
    let mut seen: HashMap<String, usize> = HashMap::new();
    let add = |people: &mut Vec<(Employee, Option<usize>, Vec<Origin>)>, seen: &mut HashMap<String, usize>, employee: Employee, catb_index: Option<usize>, warnings: &mut Vec<String>| {
        let origin = Origin { name: employee.name.clone(), group: employee.group };
        match seen.get(&people::key(links, &employee.name)) {
            None => {
                seen.insert(people::key(links, &employee.name), people.len());
                people.push((employee, catb_index, vec![origin]));
            }
            Some(&at) => {
                let first = &people[at].0.name;
                let also = if display_name(first, true) == display_name(&employee.name, true) { String::new() } else { format!(" (și ca {})", employee.name) };
                warnings.push(format!("{first}{also} este pe mai multe liste (tahograf, Categoria B, birou/garaj/oraș): în pontaj apare o singură dată."));
                people[at].2.push(origin);
            }
        }
    };
    for employee in tachograph.map(|t| t.employees.as_slice()).unwrap_or_default() {
        // Who is a truck driver is decided by the list in the settings, whatever the month on the screen says.
        let group = if settings.is_tir(&employee.name) { Group::Tir } else { Group::Tachograph };
        // Every time of a tachograph day is the tachograph's (yellow in the file), but the drives back put by hand.
        let days = employee.days.iter().map(tachograph_day).collect();
        add(&mut people, &mut seen, Employee { group, days, ..employee.clone() }, None, &mut warnings);
    }
    if let Some(book) = book {
        for (index, employee) in book.timesheet(settings).employees.into_iter().enumerate() {
            // A tachograph driver who also drove on Categoria B: one row with both (the category D hours are the tachograph's).
            // The card has the whole name, the API often one first name less ("BALTA IONEL-STEFAN" / "BALTA STEFAN").
            let free: Vec<usize> = (0..people.len()).filter(|&at| people[at].1.is_none() && people[at].0.group.is_tachograph()).collect();
            let twin = people::find(links, &employee.name, free.iter().map(|&at| people[at].0.name.as_str())).map(|i| free[i]);
            if let Some(at) = twin {
                let merged = both(&people[at].0, &employee, norm_hours, settings);
                let also = if display_name(&employee.name, true) == display_name(&merged.name, true) { String::new() } else { format!(" (în Categoria B: {})", display_name(&employee.name, false)) };
                warnings.push(format!("{}{also} a lucrat și pe tahograf (categoria D), și pe Categoria B: apare o singură dată, cu orele de pe tahograf pe galben.", merged.name));
                // The Categoria B name is the same person from now on: a staff list that writes him like Categoria B finds this row.
                seen.insert(people::key(links, &employee.name), at);
                let mut origins = std::mem::take(&mut people[at].2);
                origins.push(Origin { name: employee.name.clone(), group: employee.group });
                people[at] = (merged, Some(index), origins);
            } else {
                add(&mut people, &mut seen, employee, Some(index), &mut warnings);
            }
        }
    }
    for employee in &parts.staff {
        add(&mut people, &mut seen, employee.clone(), None, &mut warnings);
    }
    // Alphabetical like the payroll file; the sort is stable, so the order of the sources decides between equal names.
    people.sort_by(|a, b| a.0.name.cmp(&b.0.name));

    let mut employees = Vec::with_capacity(people.len());
    let mut catb_at = Vec::with_capacity(people.len());
    let mut origins = Vec::with_capacity(people.len());
    for (employee, at, from) in people {
        employees.push(employee);
        catb_at.push(at);
        origins.push(from);
    }
    let sheet = Timesheet {
        company: tachograph.map(|t| t.company.clone()).unwrap_or_default(),
        location: tachograph.map(|t| t.location.clone()).unwrap_or_default(),
        year: parts.year,
        month: parts.month,
        working_days,
        norm_hours,
        days: timesheet::month_days(parts.year, parts.month),
        employees,
        warnings: tachograph.map(|t| t.warnings.clone()).unwrap_or_default().into_iter().chain(warnings).collect(),
        notices: tachograph.map(|t| t.notices.clone()).unwrap_or_default(),
        sources: tachograph.map(|t| t.sources.clone()).unwrap_or_default(),
    };
    Assembled { sheet, catb_at, origins }
}

/// A tachograph day as the one file writes it: its own times yellow, then the drives back put by hand in the colour of the day,
/// each with a note on its start.
fn tachograph_day(day: &DayEntry) -> DayEntry {
    let own = day.own_intervals().len();
    let mut day = DayEntry { tachograph_intervals: own, ..day.clone() };
    let notes = day.intervals[own..].iter().enumerate().map(|(k, iv)| TimeNote {
        interval: own + k,
        end: false,
        text: format!("Întoarcere trecută de mână: {}–{}", crate::time::fmt_clock(iv.start), crate::time::fmt_clock(iv.end)),
    });
    day.time_notes.extend(notes.collect::<Vec<_>>());
    day
}

fn sum(a: Option<f64>, b: Option<f64>) -> Option<f64> {
    (a.is_some() || b.is_some()).then(|| a.unwrap_or(0.0) + b.unwrap_or(0.0))
}

/// One day of somebody who is on the tachograph and on Categoria B: the hours add up (`tachograph_hours` keeps the part of the
/// tachograph), the night hours add up, the times are the tachograph's and then those of the trips (their remarks follow them).
/// A code of the tachograph stays; one of Categoria B (a leave) only counts on a day with no tachograph hours.
fn day_of_both(tachograph: &DayEntry, catb: &DayEntry) -> DayEntry {
    let mut day = tachograph.clone();
    // Next to the trips of Categoria B, the two slots with a break the pontaj splits a tachograph day into would read as a drive
    // there and another one back with the Sprinter. When the card shows one drive, it is one time: from where the pontaj starts
    // it, as long as the hours the tachograph counts (the whole span of the card would add hours the day does not have). Times
    // the office typed stay.
    let own = tachograph.own_intervals();
    let one_drive = tachograph.card_intervals.len() == 1 && own.len() > 1;
    if one_drive && !catb.intervals.is_empty() && tachograph.override_intervals.is_none() {
        let start = own.iter().map(|i| i.start).min().unwrap_or_default();
        let minutes: i32 = own.iter().map(|i| i.end - i.start).sum();
        // The drives back put by hand stay after it.
        day.intervals = std::iter::once(Interval { start, end: start + minutes }).chain(tachograph.returns.iter().cloned()).collect();
        day.tachograph_intervals = 1;
        let joined = own.len() - 1;
        day.time_notes.retain(|note| note.interval < 1 || note.interval >= own.len());
        for note in day.time_notes.iter_mut().filter(|note| note.interval >= own.len()) {
            note.interval -= joined;
        }
    }
    if day.code.is_none() {
        match (tachograph.hours, &catb.code) {
            (None, Some(code)) => day.code = Some(code.clone()),
            _ => {
                day.hours = sum(tachograph.hours, catb.hours);
                day.tachograph_hours = tachograph.hours.filter(|hours| *hours > 0.0);
            }
        }
    }
    day.night_hours = sum(tachograph.night_hours, catb.night_hours);
    let before = day.intervals.len();
    day.intervals.extend(catb.intervals.iter().cloned());
    day.time_notes.extend(catb.time_notes.iter().map(|note| TimeNote { interval: note.interval + before, ..note.clone() }));
    day
}

/// The row of somebody who worked on the tachograph (category D) and on Categoria B: the tachograph's person with the days of
/// both (see [`day_of_both`]) and the totals of the sum. The norm is the tachograph's.
fn both(tachograph: &Employee, catb: &Employee, sheet_norm: i32, settings: &Settings) -> Employee {
    let days = tachograph.days.iter().enumerate().map(|(at, day)| catb.days.get(at).map_or_else(|| day.clone(), |other| day_of_both(day, other))).collect();
    let mut merged = Employee { days, ..tachograph.clone() };
    merged.totals = compute_totals(&merged, merged.norm_hours.unwrap_or(sheet_norm), settings.hours_per_day);
    merged
}

/// Suggested name of the file, e.g. `EXEMPLU SRL_Pontaj_11_2026.xlsx`.
pub fn suggested_file_name(parts: &Parts, settings: &Settings) -> String {
    crate::suggested_file_name(&assemble(parts, settings, None).sheet, settings)
}

/// Writes the workbook of the month with everybody in it.
pub fn write_xlsx(parts: &Parts, settings: &Settings, path: &Path) -> Result<()> {
    let book = parts.catb.map(|sheet| Book::new(sheet, settings));
    let Assembled { sheet, catb_at, .. } = assemble(parts, settings, book.as_ref());
    if sheet.employees.is_empty() {
        return Err(Error::new(format!("Nu este nimeni de pus în pontajul lunii {:02}.{}.", parts.month, parts.year)));
    }
    let mut workbook = Workbook::new();
    let hours_from = |index: usize, day: u32| catb_at.get(index).copied().flatten().and_then(|at| book.as_ref()?.hours_formula(at, day, settings));
    pontaj_sheet(workbook.add_worksheet(), &sheet, settings, Some(&hours_from)).map_err(xlsx_err)?;
    if let Some(tachograph) = parts.tachograph_of_the_month() {
        build_audit(workbook.add_worksheet(), tachograph, settings).map_err(xlsx_err)?;
    }
    if let Some(book) = &book {
        book.add_sheets(&mut workbook, settings).map_err(xlsx_err)?;
    }
    workbook.save(path).map_err(|e| Error::new(format!("Nu pot salva fișierul Excel: {e}")))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::roster::{self, Plan, StaffMember};

    fn people(names: &[&str], group: Group, year: i32, month: u32, settings: &Settings) -> Timesheet {
        let staff: Vec<StaffMember> = names
            .iter()
            .map(|name| StaffMember { name: (*name).into(), function: "Șofer".into(), group, plan: Plan::standard_weekdays(), note: String::new(), moves: Vec::new(), changes: Vec::new(), starts_on: None, stops_on: None })
            .collect();
        roster::build_sheet(&staff, group, year, month, settings)
    }

    fn settings() -> Settings {
        Settings { tir_drivers: vec!["Zaharia Ion".into()], ..Settings::default() }
    }

    fn names(parts: &Parts, settings: &Settings) -> Vec<(String, Group)> {
        assemble(parts, settings, None).sheet.employees.iter().map(|e| (e.name.clone(), e.group)).collect()
    }

    #[test]
    fn the_tachograph_the_truck_list_and_the_staff_come_together_in_alphabetical_order() {
        let settings = settings();
        let tachograph = people(&["Zaharia Ion", "Andrei Vasile"], Group::Tachograph, 2026, 11, &settings);
        let office = people(&["Birou Ana"], Group::Office, 2026, 11, &settings);
        let parts = Parts { year: 2026, month: 11, tachograph: Some(&tachograph), catb: None, staff: office.employees };
        assert_eq!(
            names(&parts, &settings),
            [("ANDREI VASILE".to_string(), Group::Tachograph), ("BIROU ANA".to_string(), Group::Office), ("ZAHARIA ION".to_string(), Group::Tir)],
            "a name on the list of truck drivers is green whatever the tachograph month said"
        );
        let assembled = assemble(&parts, &settings, None).sheet;
        assert_eq!((assembled.working_days, assembled.norm_hours), (20, 160), "the norm of the month: 30 November is a holiday");
    }

    #[test]
    fn a_drive_back_put_by_hand_is_not_yellow_and_has_a_note() {
        let settings = settings();
        let mut tachograph = people(&["Andrei Vasile"], Group::Tachograph, 2026, 11, &settings);
        // Monday 2 November: the day's own times, then a drive back 18:00–21:30.
        tachograph.employees[0].days[1].returns = vec![Interval { start: 18 * 60, end: 21 * 60 + 30 }];
        crate::rules::recompute(&mut tachograph, &settings);
        let own = tachograph.employees[0].days[1].own_intervals().len();
        assert!(own > 0);
        let parts = Parts { year: 2026, month: 11, tachograph: Some(&tachograph), catb: None, staff: Vec::new() };
        let assembled = assemble(&parts, &settings, None).sheet;
        let day = &assembled.employees[0].days[1];
        assert_eq!((day.tachograph_intervals, day.intervals.len()), (own, own + 1), "only the tachograph's own times are yellow");
        assert_eq!(day.intervals[own], Interval { start: 18 * 60, end: 21 * 60 + 30 });
        let notes: Vec<(usize, bool, &str)> = day.time_notes.iter().map(|n| (n.interval, n.end, n.text.as_str())).collect();
        assert_eq!(notes, [(own, false, "Întoarcere trecută de mână: 18:00–21:30")]);
        let other = &assembled.employees[0].days[2];
        assert_eq!(other.tachograph_intervals, other.intervals.len(), "a day without a drive back is all yellow");
    }

    #[test]
    fn a_tachograph_of_another_month_is_left_out_and_said_so() {
        let settings = settings();
        let october = people(&["Andrei Vasile"], Group::Tachograph, 2026, 10, &settings);
        let office = people(&["Birou Ana"], Group::Office, 2026, 11, &settings);
        let parts = Parts { year: 2026, month: 11, tachograph: Some(&october), catb: None, staff: office.employees };
        let assembled = assemble(&parts, &settings, None).sheet;
        assert_eq!(assembled.employees.len(), 1);
        assert!(assembled.warnings.iter().any(|w| w.contains("10.2026") && w.contains("11.2026")), "{:?}", assembled.warnings);
    }

    #[test]
    fn somebody_on_two_lists_is_written_once_from_the_first_one() {
        let settings = settings();
        let tachograph = people(&["Andrei Vasile"], Group::Tachograph, 2026, 11, &settings);
        let garage = people(&["andrei vasile", "Mecanic Dan"], Group::Garage, 2026, 11, &settings);
        let parts = Parts { year: 2026, month: 11, tachograph: Some(&tachograph), catb: None, staff: garage.employees };
        let assembled = assemble(&parts, &settings, None).sheet;
        let listed: Vec<(&str, Group)> = assembled.employees.iter().map(|e| (e.name.as_str(), e.group)).collect();
        assert_eq!(listed, [("ANDREI VASILE", Group::Tachograph), ("MECANIC DAN", Group::Garage)]);
        assert!(assembled.warnings.iter().any(|w| w.contains("ANDREI VASILE") && w.contains("o singură dată")), "{:?}", assembled.warnings);
    }

    /// A tachograph driver (8 hours on every working day, the plan of the helper above stands for the tachograph) who also drove two
    /// trips of 3 hours on Categoria B: on Tuesday 3 November, a working day, and on Saturday 7 November.
    fn amza_on_both(settings: &Settings) -> (Timesheet, catb::Sheet) {
        let tachograph = people(&["Amza Ion", "Birou Ana"], Group::Tachograph, 2026, 11, settings);
        let body = r#"{"data":[
            {"driver_id":5,"driver_name":"Amza Ion","trip":{"type":"eco","id":"eco-1"},"route":{"from":"Aeroport Otopeni Bucuresti","to":"Constanta"},"departure":"2026-11-03 18:00","duration_minutes":180},
            {"driver_id":5,"driver_name":"Amza Ion","trip":{"type":"eco","id":"eco-2"},"route":{"from":"Constanta","to":"Aeroport Otopeni Bucuresti"},"departure":"2026-11-07 09:00","duration_minutes":180},
            {"driver_id":6,"driver_name":"Anghel Dan","trip":{"type":"eco","id":"eco-3"},"route":{"from":"Constanta","to":"Aeroport Otopeni Bucuresti"},"departure":"2026-11-04 09:00","duration_minutes":180}
        ]}"#;
        let sheet = catb::apply_download(None, 2026, 11, &catb::api::parse_rows(body).unwrap(), "x", settings);
        (tachograph, sheet)
    }

    #[test]
    fn somebody_on_the_tachograph_and_on_categoria_b_is_one_row_with_both_and_the_tachograph_hours_marked() {
        let settings = settings();
        let (tachograph, sheet) = amza_on_both(&settings);
        let parts = Parts { year: 2026, month: 11, tachograph: Some(&tachograph), catb: Some(&sheet), staff: Vec::new() };
        let book = Book::new(&sheet, &settings);
        let assembled = assemble(&parts, &settings, Some(&book));
        let names: Vec<&str> = assembled.sheet.employees.iter().map(|e| e.name.as_str()).collect();
        assert_eq!(names, ["AMZA ION", "ANGHEL DAN", "BIROU ANA"], "Amza is there once");
        let amza = &assembled.sheet.employees[0];
        assert_eq!(assembled.catb_at[0], Some(0), "his Categoria B hours are linked to the sheets of Categoria B");
        assert_eq!(assembled.catb_at[1], Some(1));
        assert_eq!(amza.group, Group::Tachograph, "the tachograph's person: his name is yellow");
        // What Categoria B itself writes for Amza (a trip of 3 hours with the time added to the day).
        let own = book.timesheet(&settings).employees[0].days.iter().map(|d| d.hours.unwrap_or(0.0)).collect::<Vec<f64>>();
        assert!(own[2] >= 3.0 && own[6] >= 3.0 && own[1] == 0.0, "{own:?}");
        // Tuesday 3: 8 hours of the tachograph and the hours of Categoria B. Saturday 7: Categoria B only. Monday 2: the tachograph only.
        assert_eq!((amza.days[2].hours, amza.days[2].tachograph_hours), (Some(8.0 + own[2]), Some(8.0)));
        assert_eq!((amza.days[6].hours, amza.days[6].tachograph_hours), (Some(own[6]), None), "Categoria B alone keeps the colour of the day");
        assert_eq!((amza.days[1].hours, amza.days[1].tachograph_hours), (Some(8.0), Some(8.0)));
        assert_eq!(amza.totals.worked, 20.0 * 8.0 + own[2] + own[6], "the totals are those of the sum");
        assert_eq!(amza.days[2].intervals.len(), tachograph.employees[0].days[2].intervals.len() + 1, "the times of the tachograph, then the trip of Categoria B");
        assert!(assembled.sheet.warnings.iter().any(|w| w.contains("AMZA ION") && w.contains("galben")), "{:?}", assembled.sheet.warnings);
        assert!(!assembled.sheet.warnings.iter().any(|w| w.contains("pe mai multe liste")), "it is one person on purpose, not a mistake of the lists");
    }

    #[test]
    fn the_api_writing_a_first_name_less_is_still_the_tachograph_driver() {
        let settings = settings();
        let tachograph = people(&["Balta Ionel-Stefan"], Group::Tachograph, 2026, 11, &settings);
        let body = r#"{"data":[{"driver_id":7,"driver_name":"BALTA STEFAN","trip":{"type":"eco","id":"eco-9"},"route":{"from":"Aeroport Otopeni Bucuresti","to":"Constanta"},"departure":"2026-11-04 20:30","duration_minutes":240}]}"#;
        let sheet = catb::apply_download(None, 2026, 11, &catb::api::parse_rows(body).unwrap(), "x", &settings);
        let parts = Parts { year: 2026, month: 11, tachograph: Some(&tachograph), catb: Some(&sheet), staff: Vec::new() };
        let book = Book::new(&sheet, &settings);
        let assembled = assemble(&parts, &settings, Some(&book));
        let names: Vec<&str> = assembled.sheet.employees.iter().map(|e| e.name.as_str()).collect();
        assert_eq!(names, ["BALTA IONEL-STEFAN"], "one row, with the whole name of the card");
        assert_eq!(assembled.catb_at[0], Some(0));
        assert!(assembled.sheet.warnings.iter().any(|w| w.contains("BALTA IONEL-STEFAN") && w.contains("BALTA STEFAN")), "{:?}", assembled.sheet.warnings);
    }

    /// Names nothing finds alike on its own, linked by the office: Categoria B to the tachograph is one row with both (like Balta),
    /// a garage name to the same person is that row too; the rows tell which names they are made of.
    #[test]
    fn names_the_office_linked_are_one_row_in_the_file() {
        let mut settings = settings();
        let tachograph = people(&["Saiu Ionut-Stefan"], Group::Tachograph, 2026, 11, &settings);
        let body = r#"{"data":[{"driver_id":8,"driver_name":"SAYU STEFAN","trip":{"type":"eco","id":"eco-8"},"route":{"from":"Aeroport Otopeni Bucuresti","to":"Constanta"},"departure":"2026-11-07 09:00","duration_minutes":180}]}"#;
        let sheet = catb::apply_download(None, 2026, 11, &catb::api::parse_rows(body).unwrap(), "x", &settings);
        let garage = people(&["Saiu Stefan", "Mecanic Dan"], Group::Garage, 2026, 11, &settings);
        let parts = Parts { year: 2026, month: 11, tachograph: Some(&tachograph), catb: Some(&sheet), staff: garage.employees };
        let listed = |settings: &Settings| rows(&parts, settings).into_iter().map(|row| (row.name, row.origins.len())).collect::<Vec<_>>();
        assert_eq!(listed(&settings), [("MECANIC DAN".to_string(), 1), ("SAIU IONUT-STEFAN".to_string(), 1), ("SAIU STEFAN".to_string(), 1), ("SAYU STEFAN".to_string(), 1)], "not linked: three rows for him");
        // The garage name looks like the card's (same family name); the misspelt one of the API does not.
        let alike: Vec<(String, String)> = alike_rows(&rows(&parts, &settings)).into_iter().map(|(a, b)| (a.name, b.name)).collect();
        assert_eq!(alike, [("SAIU IONUT-STEFAN".to_string(), "SAIU STEFAN".to_string())]);

        people::link(&mut settings.same_people, "SAYU STEFAN", "Saiu Ionut-Stefan");
        people::link(&mut settings.same_people, "Saiu Stefan", "Saiu Ionut-Stefan");
        let together = rows(&parts, &settings);
        assert_eq!(together.iter().map(|row| row.name.as_str()).collect::<Vec<_>>(), ["MECANIC DAN", "SAIU IONUT-STEFAN"]);
        let groups: Vec<Group> = together[1].origins.iter().map(|o| o.group).collect();
        assert_eq!(groups, [Group::Tachograph, Group::CatB, Group::Garage]);
        assert!(alike_rows(&together).is_empty(), "nothing left to link");
        let book = Book::new(&sheet, &settings);
        let assembled = assemble(&parts, &settings, Some(&book));
        let saiu = assembled.sheet.employees.iter().position(|e| e.name == "SAIU IONUT-STEFAN").unwrap();
        assert_eq!(assembled.catb_at[saiu], Some(0), "his Categoria B hours are in his row");
        assert_eq!(assembled.sheet.employees[saiu].days[6].hours.map(|h| h >= 3.0), Some(true), "Saturday 7: the trip of Categoria B");
        assert!(assembled.sheet.warnings.iter().any(|w| w.contains("SAIU IONUT-STEFAN") && w.contains("SAIU STEFAN") && w.contains("o singură dată")), "{:?}", assembled.sheet.warnings);
    }

    #[test]
    fn in_the_file_the_times_of_balta_on_4_november_add_up_to_the_hours_of_the_day() {
        use calamine::{open_workbook, Data, Reader, Xlsx};
        let settings = settings();
        // The card: the Sprinter to Otopeni on 4 November, 14:28–18:32 with breaks, 3 hours counted (14:30–16:00, 17:00–18:30).
        let mut tachograph = people(&["Balta Ionel-Stefan"], Group::Tachograph, 2026, 11, &settings);
        for day in tachograph.employees[0].days.iter_mut() {
            *day = DayEntry { day: day.day, ..Default::default() };
        }
        let day = &mut tachograph.employees[0].days[3];
        (day.card_intervals, day.intervals, day.hours, day.worked_min) = (vec![Interval { start: 868, end: 1112 }], vec![Interval { start: 870, end: 960 }, Interval { start: 1020, end: 1110 }], Some(3.0), 196);
        // Categoria B: 3 November there and back, 4 November the Vito back from Otopeni at 20:30.
        let body = r#"{"data":[
            {"driver_id":7,"driver_name":"BALTA STEFAN","trip":{"type":"eco","id":"eco-1"},"route":{"from":"Constanta","to":"Aeroport Otopeni Bucuresti"},"departure":"2026-11-03 02:00","duration_minutes":180},
            {"driver_id":7,"driver_name":"BALTA STEFAN","trip":{"type":"eco","id":"eco-2"},"route":{"from":"Aeroport Otopeni Bucuresti","to":"Constanta"},"departure":"2026-11-03 08:00","duration_minutes":180},
            {"driver_id":7,"driver_name":"BALTA STEFAN","trip":{"type":"eco","id":"eco-3"},"route":{"from":"Aeroport Otopeni Bucuresti","to":"Constanta"},"departure":"2026-11-04 20:30","duration_minutes":240}
        ]}"#;
        let mut sheet = catb::apply_download(None, 2026, 11, &catb::api::parse_rows(body).unwrap(), "x", &settings);
        catb::attach_tachograph(&mut sheet, &[&tachograph], &[]);
        catb::recompute(&mut sheet, &settings);
        let parts = Parts { year: 2026, month: 11, tachograph: Some(&tachograph), catb: Some(&sheet), staff: Vec::new() };
        let path = std::env::temp_dir().join(format!("pontaj-combined-balta-{}.xlsx", std::process::id()));
        write_xlsx(&parts, &settings, &path).unwrap();
        let mut book: Xlsx<_> = open_workbook(&path).unwrap();
        let first = book.sheet_names()[0].clone();
        let values = book.worksheet_range(&first).unwrap();
        let (row, col) = (crate::excel::FIRST_DATA_ROW, u32::from(crate::excel::FIRST_DAY_COL) + 3);
        let number = |r: u32| values.get_value((r, col)).and_then(|v| match v { Data::Float(v) => Some(*v), Data::Int(v) => Some(*v as f64), Data::DateTime(v) => Some(v.as_f64()), _ => None });
        assert_eq!(number(row), Some(8.0), "3 hours of the card and 5 of Categoria B (the Vito and the hour added to it)");
        let times: Vec<f64> = (0..8).map_while(|k| number(row + 2 + k)).collect();
        assert_eq!(times.len(), 4, "two times: the Sprinter, then the Vito: {times:?}");
        let minutes = |at: f64| (at * 1440.0).round() as i32;
        let span = |from: f64, to: f64| (minutes(to) - minutes(from)).rem_euclid(1440);
        assert_eq!((minutes(times[0]), minutes(times[1])), (870, 1050), "the Sprinter from 14:30, as long as the 3 hours counted");
        assert_eq!((minutes(times[2]), minutes(times[3])), (1200, 60), "the Vito with the hour added: 20:00–01:00");
        assert_eq!(span(times[0], times[1]) + span(times[2], times[3]), 8 * 60, "the times add up to the hours of the day");
        std::fs::remove_file(&path).ok();
    }

    #[test]
    fn one_drive_on_the_card_next_to_a_trip_of_categoria_b_is_one_time_and_not_a_way_there_and_back() {
        let settings = settings();
        // Balta on Wednesday 4 November: the Sprinter to Otopeni on the card 14:28–18:32 (3 hours counted, which the pontaj splits into
        // 14:30–16:00 and 17:00–18:30), then the Vito back on Categoria B at 20:30. Thursday 5: the card only.
        let mut tachograph = people(&["Balta Ionel-Stefan"], Group::Tachograph, 2026, 11, &settings);
        let split = vec![Interval { start: 870, end: 960 }, Interval { start: 1020, end: 1110 }];
        for at in [3, 4] {
            let day = &mut tachograph.employees[0].days[at];
            (day.card_intervals, day.intervals, day.hours, day.override_intervals) = (vec![Interval { start: 868, end: 1112 }], split.clone(), Some(3.0), None);
        }
        let body = r#"{"data":[{"driver_id":7,"driver_name":"BALTA STEFAN","trip":{"type":"eco","id":"eco-9"},"route":{"from":"Aeroport Otopeni Bucuresti","to":"Constanta"},"departure":"2026-11-04 20:30","duration_minutes":240}]}"#;
        let sheet = catb::apply_download(None, 2026, 11, &catb::api::parse_rows(body).unwrap(), "x", &settings);
        let parts = Parts { year: 2026, month: 11, tachograph: Some(&tachograph), catb: Some(&sheet), staff: Vec::new() };
        let book = Book::new(&sheet, &settings);
        let own = book.timesheet(&settings).employees[0].days[3].intervals.clone();
        assert!(!own.is_empty());
        let assembled = assemble(&parts, &settings, Some(&book));
        let balta = &assembled.sheet.employees[0];
        let wednesday = &balta.days[3];
        assert_eq!(wednesday.intervals[0], Interval { start: 870, end: 1050 }, "the drive of the card as one time, from where the pontaj starts it and as long as the 3 hours");
        assert_eq!(wednesday.intervals[1..], own[..], "then the trip of Categoria B, and nothing else");
        assert_eq!(wednesday.tachograph_intervals, 1, "one yellow time");
        assert_eq!(wednesday.hours, Some(3.0 + book.timesheet(&settings).employees[0].days[3].hours.unwrap_or(0.0)), "the hours stay those of the card and of the trip");
        assert_eq!(balta.days[4].intervals, split, "a day with the card only keeps the times of the pontaj, like everybody on the tachograph");
    }

    #[test]
    fn in_the_file_the_times_of_the_tachograph_are_yellow_and_the_hours_of_categoria_b_are_a_formula_added_to_it() {
        use calamine::{open_workbook, Data, Reader, Xlsx};
        let settings = settings();
        let (tachograph, sheet) = amza_on_both(&settings);
        let parts = Parts { year: 2026, month: 11, tachograph: Some(&tachograph), catb: Some(&sheet), staff: Vec::new() };
        let path = std::env::temp_dir().join(format!("pontaj-combined-both-{}.xlsx", std::process::id()));
        write_xlsx(&parts, &settings, &path).unwrap();
        let mut book: Xlsx<_> = open_workbook(&path).unwrap();
        let first = book.sheet_names()[0].clone();
        let formulas = book.worksheet_formula(&first).unwrap();
        let styles = book.worksheet_style(&first).unwrap();
        let values = book.worksheet_range(&first).unwrap();
        let own = Book::new(&sheet, &settings).timesheet(&settings).employees[0].days.iter().map(|d| d.hours.unwrap_or(0.0)).collect::<Vec<f64>>();
        // The first person (Amza) has his hours on the first row of data, one column per day from column E.
        let (row, col) = (crate::excel::FIRST_DATA_ROW, |day: u32| u32::from(crate::excel::FIRST_DAY_COL) + day - 1);
        let fill_at = |r: u32, day: u32| styles.get((r, col(day))).and_then(|s| s.fill.as_ref()).and_then(|f| f.get_color()).map(|c| (c.red, c.green, c.blue)).filter(|c| *c != (0xFF, 0xFF, 0xFF));
        let fill = |day: u32| fill_at(row, day);
        let formula = |day: u32| formulas.get_value((row, col(day))).cloned().unwrap_or_default();
        const YELLOW: Option<(u8, u8, u8)> = Some((0xFF, 0xFF, 0x00));
        const WEEKEND: Option<(u8, u8, u8)> = Some((0xC3, 0xD6, 0x9B));
        // The hours of a day are never yellow: the colour of the day.
        assert_eq!(fill(3), None, "Tuesday 3: tachograph and Categoria B, the hours keep the colour of the day");
        // The hours follow the times below them: the formula of the day sits inside the one that adds a change of the times.
        assert!(formula(3).contains(",8+N(IF("), "{}", formula(3));
        assert_eq!(values.get_value((row, col(3))), Some(&Data::Float(8.0 + own[2])));
        assert_eq!(fill(7), WEEKEND, "Saturday 7: Categoria B only: the green of the weekend");
        assert!(formula(7).contains("'Pontaj zilnic'") || formula(7).contains("Pontaj zilnic"), "{}", formula(7));
        assert_eq!(values.get_value((row, col(7))), Some(&Data::Float(own[6])));
        assert_eq!(fill(2), None, "Monday 2: only the tachograph, the hours are not yellow either");
        assert_eq!(values.get_value((row, col(2))), Some(&Data::Float(8.0)));
        // The times under them: those of the tachograph are yellow, those of Categoria B after them are not.
        let on_card = tachograph.employees[0].days[2].intervals.len() as u32;
        assert!(on_card > 0);
        let times = row + 2;
        for k in 0..2 * on_card {
            assert_eq!(fill_at(times + k, 3), YELLOW, "Tuesday 3, time {k} of the tachograph");
        }
        assert!(values.get_value((times + 2 * on_card, col(3))).is_some(), "the trip of Categoria B is written after the card");
        assert_eq!((fill_at(times + 2 * on_card, 3), fill_at(times + 2 * on_card + 1, 3)), (None, None), "Tuesday 3, the trip of Categoria B");
        assert_eq!((fill_at(times, 2), fill_at(times + 1, 2)), (YELLOW, YELLOW), "Monday 2, the tachograph");
        assert_eq!((fill_at(times, 7), fill_at(times + 1, 7)), (WEEKEND, WEEKEND), "Saturday 7, Categoria B on a weekend");
        std::fs::remove_file(&path).ok();
    }

    #[test]
    fn a_month_with_nobody_is_not_written() {
        let parts = Parts { year: 2026, month: 11, tachograph: None, catb: None, staff: Vec::new() };
        let path = std::env::temp_dir().join(format!("pontaj-combined-empty-{}.xlsx", std::process::id()));
        let error = write_xlsx(&parts, &Settings::default(), &path).unwrap_err().to_string();
        assert!(error.contains("11.2026"), "{error}");
        assert!(!path.exists());
    }
}
