//! The one Excel file of everybody (tachograph, truck drivers, Categoria B, office, garage, city), written and read back:
//! the order of the names, the colour of each name, the norm of each person and the hours of the Categoria B drivers
//! (formulas over their own sheets, recomputed here) against the file the Categoria B mode writes alone.

mod support;

use std::path::{Path, PathBuf};

use calamine::{open_workbook, Reader, Xlsx};
use pontaj_core::combined::{self, Parts};
use pontaj_core::roster::{self, Plan, StaffMember};
use pontaj_core::settings::Settings;
use pontaj_core::timesheet::{display_name, Group, Timesheet};
use pontaj_core::{catb, recompute};

use support::formula::Engine;
use support::month;
use support::workbook::Workbook;

const YEAR: i32 = 2026;
const MONTH: u32 = 11;
/// The first row of the people on the first sheet (zero-based) and the columns the test reads.
const FIRST_ROW: u32 = 10;
const NAME_COL: u32 = 1;
const FIRST_DAY_COL: u32 = 4;
/// November has 30 days: the totals start on the column after the last day.
const NOT_WORKED_COL: u32 = FIRST_DAY_COL + 30 + 2;

fn temp(name: &str) -> PathBuf {
    std::env::temp_dir().join(format!("pontaj-combined-{name}-{}.xlsx", std::process::id()))
}

fn staff(names: &[&str], group: Group, plan: Plan) -> Vec<StaffMember> {
    names.iter().map(|name| StaffMember { name: (*name).into(), function: "Funcție".into(), group, plan: plan.clone(), note: String::new(), moves: Vec::new(), changes: Vec::new(), starts_on: None, stops_on: None }).collect()
}

fn settings() -> Settings {
    Settings { tir_drivers: vec!["Zaharia Ion".into()], ..Settings::default() }
}

/// A tachograph month made of people with typed hours (the reports themselves are not needed to see how the file is put together).
fn tachograph(settings: &Settings) -> Timesheet {
    let drivers = staff(&["Zaharia Ion", "Andrei Vasile"], Group::Office, Plan::standard_weekdays());
    let mut sheet = roster::build_sheet(&drivers, Group::Office, YEAR, MONTH, settings);
    for employee in &mut sheet.employees {
        employee.group = Group::Tachograph;
    }
    recompute(&mut sheet, settings);
    sheet
}

/// (row, name) of every person of the first sheet.
fn people(sheet: &support::workbook::Sheet) -> Vec<(u32, String)> {
    let last = sheet.values.keys().map(|(row, _)| *row).max().unwrap_or(0);
    let total = (FIRST_ROW..=last).find(|row| sheet.text(*row, 0).is_some_and(|text| text.trim() == "TOTAL")).unwrap_or(last + 1);
    (FIRST_ROW..total).filter_map(|row| sheet.text(row, NAME_COL).map(|name| (row, name))).collect()
}

/// The colour of the name cell, as (red, green, blue).
fn name_color(path: &Path, row: u32) -> (u8, u8, u8) {
    let mut workbook: Xlsx<_> = open_workbook(path).expect("the file opens");
    let name = workbook.sheet_names()[0].clone();
    let styles = workbook.worksheet_style(&name).expect("the styles of the first sheet");
    let color = styles.get((row, NAME_COL)).and_then(|style| style.fill.as_ref()).and_then(|fill| fill.get_color()).expect("a filled name");
    (color.red, color.green, color.blue)
}

#[test]
fn everybody_is_on_the_first_sheet_in_alphabetical_order_with_the_colour_of_the_group_and_the_hours_of_categoria_b_are_still_formulas() {
    let settings = settings();
    let tachograph = tachograph(&settings);
    let (catb_sheet, _) = month::downloaded(7, YEAR, MONTH, 3, &settings);
    let mut staff = roster::build_sheet(&staff(&["Birou Ana"], Group::Office, Plan::standard_weekdays()), Group::Office, YEAR, MONTH, &settings).employees;
    staff.extend(roster::build_sheet(&staff_city(), Group::City, YEAR, MONTH, &settings).employees);

    let parts = Parts { year: YEAR, month: MONTH, tachograph: Some(&tachograph), catb: Some(&catb_sheet), staff };
    let path = temp("all");
    combined::write_xlsx(&parts, &settings, &path).expect("the combined file is written");
    let workbook = Workbook::read(&path);

    let sheet_names: Vec<&str> = workbook.sheets.iter().map(|s| s.name.as_str()).collect();
    assert_eq!(sheet_names[..2], ["Pontaj 11.2026", "Verificare"], "{sheet_names:?}");
    for name in ["Sinteză", "Pontaj zilnic", "Detaliu"] {
        assert!(sheet_names.contains(&name), "{name} is in the file: {sheet_names:?}");
    }

    let listed = people(&workbook.sheets[0]);
    let names: Vec<&str> = listed.iter().map(|(_, name)| name.as_str()).collect();
    let mut sorted = names.clone();
    sorted.sort_unstable();
    assert_eq!(names, sorted, "alphabetical, like the payroll file");
    let expected = ["ALFA DOI", "ANDREI VASILE", "BIROU ANA", "CITADIN DAN", "STEFANESCU PROBA", "TESTESCU UNU", "ZAHARIA ION"];
    assert_eq!(names.iter().map(|n| display_name(n, true)).collect::<Vec<_>>(), expected);

    // Yellow for the tachograph, green for the truck driver, white for Categoria B, the office and the city.
    let yellow = (0xFF, 0xFF, 0x00);
    let green = (0x92, 0xD0, 0x50);
    let white = (0xFF, 0xFF, 0xFF);
    let colors: Vec<(u8, u8, u8)> = listed.iter().map(|(row, _)| name_color(&path, *row)).collect();
    assert_eq!(colors, [white, yellow, white, white, white, white, green]);

    // The norm: the same for everybody, the 20 working days of November (30 November, a holiday, left out of the ceiling of Categoria B too).
    let engine = Engine::new(&workbook);
    let norm_of = |name: &str| {
        let (row, _) = listed.iter().find(|(_, n)| display_name(n, true) == name).unwrap();
        workbook.sheets[0].formulas.get(&(*row, NOT_WORKED_COL)).cloned().unwrap_or_default()
    };
    assert!(norm_of("BIROU ANA").starts_with("MAX(0,160-"), "{}", norm_of("BIROU ANA"));
    assert!(norm_of("ANDREI VASILE").starts_with("MAX(0,160-"));
    assert!(norm_of("ALFA DOI").starts_with("MAX(0,160-"), "{}", norm_of("ALFA DOI"));

    // The hours of the Categoria B drivers are the ones of the file Categoria B writes alone, day by day.
    let alone_path = temp("alone");
    catb::excel::write_xlsx(&catb_sheet, &settings, &alone_path).expect("the Categoria B file is written");
    let alone = Workbook::read(&alone_path);
    let alone_engine = Engine::new(&alone);
    let alone_people = people(&alone.sheets[0]);
    assert_eq!(alone_people.len(), 3);
    for (alone_row, name) in &alone_people {
        let (row, _) = listed.iter().find(|(_, n)| n == name).unwrap_or_else(|| panic!("{name} is in the combined file"));
        for col in FIRST_DAY_COL..FIRST_DAY_COL + 30 {
            let (together, apart) = (engine.value(0, *row, col), alone_engine.value(0, *alone_row, col));
            assert!(together == apart || (together.is_blank() && apart.is_blank()), "{name}, column {col}: {} in the combined file, {} alone", together.show(), apart.show());
        }
    }
    std::fs::remove_file(&path).ok();
    std::fs::remove_file(&alone_path).ok();
}

/// The hours of a day follow its start and end times: untouched, every day computes to what the app wrote; a time changed by hand
/// in the file changes the hours of that day (rounded like the app: 20 minutes and more round up) and the total of the month.
#[test]
fn a_time_changed_by_hand_in_the_file_changes_the_hours_of_the_day() {
    use support::workbook::Value;
    let settings = settings();
    let tachograph = tachograph(&settings);
    let (catb_sheet, _) = month::downloaded(7, YEAR, MONTH, 3, &settings);
    let staff = roster::build_sheet(&staff(&["Birou Ana"], Group::Office, Plan::standard_weekdays()), Group::Office, YEAR, MONTH, &settings).employees;
    let parts = Parts { year: YEAR, month: MONTH, tachograph: Some(&tachograph), catb: Some(&catb_sheet), staff };
    let path = temp("by-hand");
    combined::write_xlsx(&parts, &settings, &path).expect("the file is written");
    let mut workbook = Workbook::read(&path);
    std::fs::remove_file(&path).ok();
    let number = |v: Value| v.num().unwrap_or(0.0);

    // Untouched: what Excel computes is what the app wrote, on every day of everybody.
    let listed = people(&workbook.sheets[0]);
    {
        let engine = Engine::new(&workbook);
        for (row, name) in &listed {
            for col in FIRST_DAY_COL..FIRST_DAY_COL + 30 {
                let (computed, written) = (engine.value(0, *row, col), workbook.sheets[0].value(*row, col));
                assert!(computed == written || (computed.is_blank() && written.is_blank()), "{name}, column {col}: {} computed, {} written", computed.show(), written.show());
            }
        }
    }

    // Birou Ana, Monday 2 November: the end moved 1:30 later gives 2 hours more (the 30 minutes round up), and the month too.
    let (row, _) = *listed.iter().find(|(_, n)| display_name(n, true) == "BIROU ANA").unwrap();
    let (col, start, end, worked) = (FIRST_DAY_COL + 1, row + 2, row + 3, FIRST_DAY_COL + 30);
    let (hours, total) = {
        let engine = Engine::new(&workbook);
        (number(engine.value(0, row, col)), number(engine.value(0, row, worked)))
    };
    assert!(hours > 0.0, "a working Monday");
    let end_time = number(workbook.sheets[0].value(end, col));
    let set = |wb: &mut Workbook, r: u32, value: Value| {
        wb.sheets[0].values.insert((r, col), value);
    };
    set(&mut workbook, end, Value::Num(end_time + 90.0 / 1440.0));
    {
        let engine = Engine::new(&workbook);
        assert_eq!(number(engine.value(0, row, col)), hours + 2.0);
        assert_eq!(number(engine.value(0, row, worked)), total + 2.0);
    }
    // Ten minutes more than the app wrote stay under the rounding: the day is as before.
    set(&mut workbook, end, Value::Num(end_time + 10.0 / 1440.0));
    assert_eq!(number(Engine::new(&workbook).value(0, row, col)), hours);
    // Both times wiped: the day has no hours left.
    set(&mut workbook, end, Value::Empty);
    set(&mut workbook, start, Value::Empty);
    assert_eq!(number(Engine::new(&workbook).value(0, row, col)), 0.0);
    // A free day with times typed in: 22:00 to 06:30 over midnight is 8:30, 9 hours.
    let sunday = FIRST_DAY_COL;
    assert!(number(Engine::new(&workbook).value(0, row, sunday)) == 0.0, "Sunday 1 is free");
    workbook.sheets[0].values.insert((start, sunday), Value::Num(22.0 / 24.0));
    workbook.sheets[0].values.insert((end, sunday), Value::Num(6.5 / 24.0));
    assert_eq!(number(Engine::new(&workbook).value(0, row, sunday)), 9.0);
}

fn staff_city() -> Vec<StaffMember> {
    let plan = Plan::standard_rotation(chrono::NaiveDate::from_ymd_opt(2026, 10, 30).unwrap());
    staff(&["Citadin Dan"], Group::City, plan)
}

#[test]
fn without_a_tachograph_or_categoria_b_the_staff_is_still_a_file() {
    let settings = settings();
    let staff = roster::build_sheet(&staff_city(), Group::City, YEAR, MONTH, &settings).employees;
    let parts = Parts { year: YEAR, month: MONTH, tachograph: None, catb: None, staff };
    let path = temp("staff");
    combined::write_xlsx(&parts, &settings, &path).expect("the file is written");
    let workbook = Workbook::read(&path);
    assert_eq!(workbook.sheets.iter().map(|s| s.name.as_str()).collect::<Vec<_>>(), ["Pontaj 11.2026"], "no tachograph and no Categoria B: only the pontaj");
    assert_eq!(people(&workbook.sheets[0]).len(), 1);
    std::fs::remove_file(&path).ok();
}

/// A leave on somebody of the staff: the code columns and the overtime of the file are formulas, and what they compute is what the
/// screen shows (the hours of a shift of 12 hours, a leave on the days off, the overtime that leaves out the leaves).
#[test]
fn the_formulas_of_the_leaves_give_what_the_screen_shows() {
    use pontaj_core::leave::LeavePlan;
    let date = |day: u32| chrono::NaiveDate::from_ymd_opt(YEAR, MONTH, day).unwrap();
    let leave = |name: &str, group: Group, code: &str, from: u32, to: u32, on_free_days: bool| LeavePlan {
        id: format!("{name}-{code}"),
        group,
        name: name.into(),
        driver_id: None,
        code: code.into(),
        from: date(from),
        to: date(to),
        on_free_days,
    };
    let office = staff(&["Birou Ana"], Group::Office, Plan::standard_weekdays());
    let city = staff_city();
    let mut settings = settings();
    settings.roster = [office.clone(), city.clone()].concat();
    // 9 – 15 November 2026 is Monday – Sunday: a leave over the weekend too; the cycle person takes a leave over shifts of 12 hours.
    settings.leaves = vec![leave("Birou Ana", Group::Office, "CO", 9, 15, true), leave("Citadin Dan", Group::City, "CM", 3, 8, false)];
    let mut employees = roster::build_sheet(&office, Group::Office, YEAR, MONTH, &settings).employees;
    employees.extend(roster::build_sheet(&city, Group::City, YEAR, MONTH, &settings).employees);

    let ana = employees.iter().find(|e| e.name == "BIROU ANA").unwrap().totals.clone();
    let dan = employees.iter().find(|e| e.name == "CITADIN DAN").unwrap().totals.clone();
    assert_eq!(ana.code_hours[0], 40.0, "CO: the five working days; Saturday and Sunday show the code but are not counted");
    assert!(dan.code_hours[1] >= 24.0 && dan.code_hours[1] % 12.0 == 0.0, "CM counts shifts of 12 hours: {}", dan.code_hours[1]);
    assert_eq!((ana.overtime, dan.overtime), (0.0, 0.0), "a leave is not an overtime");

    let parts = Parts { year: YEAR, month: MONTH, tachograph: None, catb: None, staff: employees };
    let path = temp("leaves");
    combined::write_xlsx(&parts, &settings, &path).expect("the file is written");
    let workbook = Workbook::read(&path);
    let engine = Engine::new(&workbook);
    let first_total = FIRST_DAY_COL + 30;
    let overtime = first_total + 3 + 11;
    let mut compared = 0;
    for (row, name) in people(&workbook.sheets[0]) {
        for col in first_total..=overtime {
            if col == first_total + 1 {
                continue; // the night hours sit on the next row
            }
            let (computed, written) = (engine.value(0, row, col), workbook.sheets[0].value(row, col));
            assert_eq!(computed.num().unwrap_or(0.0), written.num().unwrap_or(0.0), "{name}, column {col}: the formula gives {} and the file shows {}", computed.show(), written.show());
            compared += 1;
        }
    }
    assert_eq!(compared, 2 * 14);
    std::fs::remove_file(&path).ok();
}

/// Somebody hired on the 16th and somebody dismissed from the 10th: the file has their norm (a number of their own, not the month's),
/// the formulas still give what the screen shows, and the days they are not employed on are grey and empty.
#[test]
fn the_norm_of_somebody_hired_or_dismissed_in_the_month_is_in_the_file() {
    let date = |day: u32| chrono::NaiveDate::from_ymd_opt(YEAR, MONTH, day).unwrap();
    let mut staff_list = staff(&["Angajat Nou", "Plecat Ion"], Group::Office, Plan::standard_weekdays());
    staff_list[0].starts_on = Some(date(16));
    staff_list[1].stops_on = Some(date(10));
    let mut settings = settings();
    settings.roster = staff_list.clone();
    let employees = roster::build_sheet(&staff_list, Group::Office, YEAR, MONTH, &settings).employees;
    let by_name = |name: &str| employees.iter().find(|e| e.name == name).unwrap();
    assert_eq!((by_name("ANGAJAT NOU").norm_hours, by_name("PLECAT ION").norm_hours), (Some(80), Some(48)));
    assert_eq!((by_name("ANGAJAT NOU").totals.worked, by_name("PLECAT ION").totals.worked), (80.0, 48.0));

    let parts = Parts { year: YEAR, month: MONTH, tachograph: None, catb: None, staff: employees.clone() };
    let path = temp("hired");
    combined::write_xlsx(&parts, &settings, &path).expect("the file is written");
    let workbook = Workbook::read(&path);
    let engine = Engine::new(&workbook);
    let first_total = FIRST_DAY_COL + 30;
    let mut compared = 0;
    for (row, name) in people(&workbook.sheets[0]) {
        for col in first_total..=first_total + 3 + 11 {
            if col == first_total + 1 {
                continue; // the night hours sit on the next row
            }
            let (computed, written) = (engine.value(0, row, col), workbook.sheets[0].value(row, col));
            assert_eq!(computed.num().unwrap_or(0.0), written.num().unwrap_or(0.0), "{name}, column {col}: the formula gives {} and the file shows {}", computed.show(), written.show());
            compared += 1;
        }
        // No hours on the days before the hire and after the dismissal.
        let hours: Vec<f64> = (0..30).map(|day| workbook.sheets[0].value(row, FIRST_DAY_COL + day).num().unwrap_or(0.0)).collect();
        let worked_days = hours.iter().filter(|h| **h > 0.0).count();
        assert_eq!(worked_days, if name == "ANGAJAT NOU" { 10 } else { 6 }, "{name}");
    }
    assert_eq!(compared, 2 * 14);
    std::fs::remove_file(&path).ok();
}
