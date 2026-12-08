//! New employees. Once each time the app starts, the trips of the three whole months before the month on screen are asked from
//! the API (all of them, category D included: whoever drove anything for the firm is not new); a driver of the month with no trip
//! at all in those months is a new employee. His norm in the month counts from the day he started (the first day he worked):
//! 8 h × the Mon–Fri days from it to the end of the month; the days before it are not his (grey in the pontaj).
//! The answer is kept with the month ([`Sheet::known_before`]), so a later start without internet still knows; before the first
//! check nobody is new.

use std::collections::BTreeSet;

use chrono::{Datelike, Months, NaiveDate};

use super::api::{fetch_range, ApiRow};
use super::config::CatbSettings;
use super::model::{KnownBefore, Sheet};
use crate::{Error, Result};

/// Whole months looked at before the month.
pub const MONTHS_BACK: u32 = 3;

/// The days the check asks for: from the 1st of the month three months back to the last day before the month (at most 92 days,
/// which the API allows in one request).
pub fn window(year: i32, month: u32) -> Option<(NaiveDate, NaiveDate)> {
    let first = NaiveDate::from_ymd_opt(year, month, 1)?;
    Some((first.checked_sub_months(Months::new(MONTHS_BACK))?, first.pred_opt()?))
}

/// What the answer of the API tells: who drove in the window.
pub fn known(rows: &[ApiRow], from: NaiveDate, to: NaiveDate, checked_at: &str) -> KnownBefore {
    let ids: BTreeSet<i64> = rows.iter().filter(|row| (from..=to).contains(&row.departure.date())).map(|row| row.driver_id).collect();
    KnownBefore { from: Some(from), to: Some(to), checked_at: checked_at.to_string(), ids: ids.into_iter().collect() }
}

/// Asks the API who drove in the three months before `year`/`month` (one request).
pub fn check(cfg: &CatbSettings, year: i32, month: u32) -> Result<KnownBefore> {
    let (from, to) = window(year, month).ok_or_else(|| Error::new("Luna aleasă nu este validă."))?;
    let parsed = fetch_range(cfg, from, to)?;
    Ok(known(&parsed.rows, from, to, &chrono::Local::now().format("%d.%m.%Y %H:%M").to_string()))
}

/// Keeps the answer with the month (only one for this very month; the sheet must be recomputed afterwards).
pub fn remember(sheet: &mut Sheet, known: KnownBefore) {
    if known.from.zip(window(sheet.year, sheet.month).map(|w| w.0)).is_some_and(|(a, b)| a == b) {
        sheet.known_before = Some(known);
    }
}

/// Marks each driver of the sheet as new or not, by the last answer kept.
pub(super) fn mark(sheet: &mut Sheet) {
    let known = sheet.known_before.as_ref();
    for driver in &mut sheet.drivers {
        driver.new_hire = known.is_some_and(|k| !k.ids.contains(&driver.id));
    }
}

/// "septembrie–noiembrie 2026" for the window.
pub fn window_text(known: &KnownBefore) -> String {
    match (known.from, known.to) {
        (Some(from), Some(to)) if from.year() == to.year() => format!("{}–{} {}", crate::calendar::month_name(from.month()).to_lowercase(), crate::calendar::month_name(to.month()).to_lowercase(), to.year()),
        (Some(from), Some(to)) => format!("{} {}–{} {}", crate::calendar::month_name(from.month()).to_lowercase(), from.year(), crate::calendar::month_name(to.month()).to_lowercase(), to.year()),
        _ => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::super::api::parse_rows;
    use super::super::compute::recompute;
    use super::super::merge::tests::row;
    use super::super::{apply_download, DriverLimit};
    use super::*;
    use crate::settings::Settings;

    fn day(y: i32, m: u32, d: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(y, m, d).unwrap()
    }

    #[test]
    fn the_window_is_the_three_whole_months_before() {
        assert_eq!(window(2026, 12), Some((day(2026, 9, 1), day(2026, 11, 30))));
        assert_eq!(window(2027, 2), Some((day(2026, 11, 1), day(2027, 1, 31))), "across the new year");
        assert_eq!(window(2026, 3), Some((day(2025, 12, 1), day(2026, 2, 28))));
        for month in 1..=12 {
            let (from, to) = window(2026, month).unwrap();
            assert!((to - from).num_days() + 1 <= 93, "one request is enough for {month}");
        }
    }

    fn november(rows: Vec<ApiRow>) -> Sheet {
        let mut sheet = apply_download(None, 2026, 11, &super::super::api::Parsed { rows, ..Default::default() }, "x", &Settings::default());
        recompute(&mut sheet, &Settings::default());
        sheet
    }

    fn rows_of_the_month() -> Vec<ApiRow> {
        vec![
            row(1, "Vechi Ion", "eco-1", "2026-11-03 05:00", "2026-11-03 08:00"),
            row(2, "Nou Vasile", "eco-2", "2026-11-17 05:00", "2026-11-17 08:00"),
        ]
    }

    #[test]
    fn a_driver_without_trips_in_the_three_months_before_is_new_and_has_the_norm_from_his_start() {
        let mut sheet = november(rows_of_the_month());
        assert!(sheet.drivers.iter().all(|d| !d.new_hire && d.cap_min == Some(sheet.cap_min)), "before the first check nobody is new");

        // The API: Vechi drove in August (outside the window) and in October; Nou only in August, long before.
        let (from, to) = window(2026, 11).unwrap();
        let before = vec![
            row(1, "Vechi Ion", "eco-a", "2026-10-20 05:00", "2026-10-20 08:00"),
            row(1, "Vechi Ion", "eco-b", "2026-07-20 05:00", "2026-07-20 08:00"),
            row(2, "Nou Vasile", "eco-c", "2026-07-25 05:00", "2026-07-25 08:00"),
        ];
        let known = known(&before, from, to, "04.12.2026 10:00");
        assert_eq!(known.ids, [1]);
        remember(&mut sheet, known);
        recompute(&mut sheet, &Settings::default());

        let vechi = sheet.drivers.iter().find(|d| d.id == 1).unwrap();
        let nou = sheet.drivers.iter().find(|d| d.id == 2).unwrap();
        assert!(!vechi.new_hire && vechi.cap_min == Some(sheet.cap_min));
        assert!(nou.new_hire);
        assert_eq!(vechi.started, None);
        // He started on Tuesday 17 November: 17–20 and 23–27 are 9 working days (30 is a holiday), 8 hours each.
        assert_eq!(nou.started, Some(day(2026, 11, 17)));
        assert_eq!(nou.cap_min, Some(9 * 8 * 60), "the ceiling of the days from his start");
        assert_eq!(nou.totals.over_min, 0);
        assert!(nou.alerts.iter().any(|a| a.code == "new_hire" && a.text.contains("17.11.2026")));

        // In the pontaj his norm is that of the days from his start, and the days before are not his.
        let timesheet = super::super::pontaj::to_timesheet(&sheet, &Settings::default());
        let employee = timesheet.employees.iter().find(|e| e.name.to_lowercase().contains("nou")).unwrap();
        assert!(employee.new_hire);
        assert_eq!(employee.norm_hours, Some(72));
        assert_eq!(employee.days.iter().filter(|d| d.not_employed).map(|d| d.day).collect::<Vec<_>>(), (1..=16).collect::<Vec<_>>());
        assert!(employee.totals.worked > 0.0);
        assert_eq!(employee.totals.not_worked, 72.0 - employee.totals.worked, "only the hours of the days from his start are asked");
        let old = timesheet.employees.iter().find(|e| e.name.to_lowercase().contains("vechi")).unwrap();
        assert!(!old.new_hire && old.totals.not_worked > 100.0, "the others keep the norm of the month");
    }

    #[test]
    fn the_excel_file_tags_the_new_employee_and_asks_the_hours_from_his_start() {
        use calamine::{open_workbook, Data, Reader, Xlsx};
        let mut sheet = november(rows_of_the_month());
        let (from, to) = window(2026, 11).unwrap();
        remember(&mut sheet, known(&[row(1, "Vechi Ion", "eco-a", "2026-10-20 05:00", "2026-10-20 08:00")], from, to, "x"));
        recompute(&mut sheet, &Settings::default());
        let dir = std::env::temp_dir().join(format!("pontaj-newcomers-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("noi.xlsx");
        super::super::excel::write_xlsx(&sheet, &Settings::default(), &path).unwrap();
        let mut book: Xlsx<_> = open_workbook(&path).unwrap();
        let texts = |range: &calamine::Range<Data>| range.rows().flat_map(|r| r.iter()).filter_map(|c| if let Data::String(s) = c { Some(s.clone()) } else { None }).collect::<Vec<_>>();
        let mut tagged = 0;
        let mut from_start = 0;
        for name in book.sheet_names() {
            let range = book.worksheet_range(&name).unwrap();
            let texts = texts(&range);
            tagged += texts.iter().filter(|t| t.contains("ANGAJAT NOU") || t.contains("angajat nou")).count();
            from_start += texts.iter().filter(|t| t.contains("angajat nou din 17.11.2026: normă de la data începerii (72:00)")).count();
        }
        std::fs::remove_dir_all(&dir).ok();
        assert!(tagged >= 2, "the pontaj and the summary's remarks say it: {tagged}");
        assert!(from_start >= 1, "the remarks give his start and his norm");
    }

    #[test]
    fn a_new_employee_with_a_ceiling_of_his_own_keeps_it() {
        let mut settings = Settings::default();
        settings.catb.driver_limits = vec![DriverLimit { id: 2, name: "Nou Vasile".into(), week_max_min: None, month_max_min: Some(60) }];
        let mut sheet = november(rows_of_the_month());
        let (from, to) = window(2026, 11).unwrap();
        remember(&mut sheet, known(&[row(1, "Vechi Ion", "eco-a", "2026-10-20 05:00", "2026-10-20 08:00")], from, to, "x"));
        recompute(&mut sheet, &settings);
        let nou = sheet.drivers.iter().find(|d| d.id == 2).unwrap();
        assert!(nou.new_hire);
        assert_eq!(nou.cap_min, Some(60));
        assert!(nou.totals.over_min > 0, "the office set a ceiling for him: it holds");
    }

    #[test]
    fn an_answer_for_another_month_is_not_kept_and_the_answer_survives_a_download() {
        let mut sheet = november(rows_of_the_month());
        let (from, to) = window(2026, 10).unwrap();
        remember(&mut sheet, known(&[], from, to, "x"));
        assert!(sheet.known_before.is_none());

        let (from, to) = window(2026, 11).unwrap();
        remember(&mut sheet, known(&[], from, to, "x"));
        let sheet = apply_download(Some(sheet), 2026, 11, &super::super::api::Parsed { rows: rows_of_the_month(), ..Default::default() }, "y", &Settings::default());
        assert!(sheet.known_before.is_some());
        assert!(sheet.drivers.iter().all(|d| d.new_hire), "nobody drove before: both are new");
    }

    #[test]
    fn category_d_trips_count_as_having_worked_before() {
        let body = r#"{"data":[{"driver_id":5,"driver_name":"Autocar Ion","trip":{"type":"eco","id":"eco-9"},"route":{"from":"Constanta","to":"Kalambaka"},"departure":"2026-10-02 05:00","duration_minutes":600,"car":{"tag":"CT-1","model":"TOURISMO","seats":55}}]}"#;
        let (from, to) = window(2026, 11).unwrap();
        assert_eq!(known(&parse_rows(body).unwrap().rows, from, to, "x").ids, [5]);
    }

    #[test]
    fn the_window_reads_as_months() {
        let (from, to) = window(2026, 12).unwrap();
        assert_eq!(window_text(&known(&[], from, to, "x")), "septembrie–noiembrie 2026");
        let (from, to) = window(2027, 2).unwrap();
        assert_eq!(window_text(&known(&[], from, to, "x")), "noiembrie 2026–ianuarie 2027");
    }
}
