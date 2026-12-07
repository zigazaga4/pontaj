//! What the tachograph reports say about the drivers of Categoria B.
//!
//! A driver of Categoria B who also drives a category D car (a Sprinter) has those trips on the tachograph: the API leaves them
//! out (see [`super::category_d`]). When he goes to Otopeni with the Sprinter and comes back with a Vito of Categoria B, the
//! sheet sees only the way back and would add a drive to Otopeni nobody made (see [`super::transfers`]). The tachograph shows
//! when he really drove, so it explains the way instead.
//!
//! The reports are read into the app whenever they come, often days or a week after the trips. That is why nothing here is
//! kept as a decision: every time a month of Categoria B is opened or downloaded, the periods of the tachograph are brought in
//! again ([`attach`]), and the drives between the trips are made again from them.

use chrono::{Duration, NaiveDate};

use super::model::{Sheet, TachographSpan};
use crate::timesheet::{Employee, Timesheet};

/// The periods of work on the card of one person in one month: the joined periods of each day (what the card shows), or the
/// times written for the day when the card has none (a day typed by hand).
fn spans_of(employee: &Employee, year: i32, month: u32) -> Vec<TachographSpan> {
    let mut spans = Vec::new();
    for day in &employee.days {
        let Some(midnight) = NaiveDate::from_ymd_opt(year, month, day.day).and_then(|d| d.and_hms_opt(0, 0, 0)) else { continue };
        let periods = if day.card_intervals.is_empty() { &day.intervals } else { &day.card_intervals };
        for period in periods.iter().filter(|p| p.end > p.start) {
            spans.push(TachographSpan { start: midnight + Duration::minutes(i64::from(period.start)), end: midnight + Duration::minutes(i64::from(period.end)) });
        }
    }
    spans
}

/// Gives every driver of the sheet his periods on the tachograph (the months beside this one included, for the drives at the
/// turn of the month) and the name he has there, found by [`crate::people::find`] (the names the office linked first); a driver
/// who is on no report gets none, so a report taken out of the app stops explaining anything.
pub fn attach(sheet: &mut Sheet, months: &[&Timesheet], links: &[crate::people::SamePerson]) {
    for driver in &mut sheet.drivers {
        let mut spans = Vec::new();
        let mut name = String::new();
        for month in months {
            let Some(at) = crate::people::find(links, &driver.name, month.employees.iter().map(|e| e.name.as_str())) else { continue };
            let employee = &month.employees[at];
            spans.extend(spans_of(employee, month.year, month.month));
            if name.is_empty() || (month.year, month.month) == (sheet.year, sheet.month) {
                name.clone_from(&employee.name);
            }
        }
        spans.sort();
        spans.dedup();
        driver.tachograph = spans;
        driver.tachograph_name = name;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::catb::model::Driver;
    use crate::timesheet::{DayEntry, Group, Interval};

    fn employee(name: &str, days: Vec<(u32, Vec<(i32, i32)>)>) -> Employee {
        let days = days
            .into_iter()
            .map(|(day, periods)| DayEntry { day, card_intervals: periods.into_iter().map(|(start, end)| Interval { start, end }).collect(), ..Default::default() })
            .collect();
        Employee {
            name: name.into(),
            function: String::new(),
            location: String::new(),
            group: Group::Tachograph,
            norm_hours: None,
            new_hire: false,
            activities: Vec::new(),
            applied_leaves: Vec::new(),
            days,
            totals: Default::default(),
        }
    }

    fn month(year: i32, month: u32, employees: Vec<Employee>) -> Timesheet {
        Timesheet { company: String::new(), location: String::new(), year, month, working_days: 0, norm_hours: 0, days: Vec::new(), employees, warnings: Vec::new(), notices: Vec::new(), sources: Vec::new() }
    }

    fn at(text: &str) -> chrono::NaiveDateTime {
        chrono::NaiveDateTime::parse_from_str(text, "%Y-%m-%d %H:%M").unwrap()
    }

    #[test]
    fn a_driver_gets_his_periods_from_the_card_under_his_longer_name_and_from_the_month_before() {
        let november = month(2026, 11, vec![employee("BALTA IONEL-STEFAN", vec![(4, vec![(868, 1112)]), (8, vec![(1422, 1659)])]), employee("BANU MARIAN", vec![(4, vec![(600, 700)])])]);
        let october = month(2026, 10, vec![employee("BALTA IONEL-STEFAN", vec![(31, vec![(1200, 1300)])])]);
        let mut sheet = Sheet { year: 2026, month: 11, drivers: vec![Driver { id: 1, name: "BALTA STEFAN".into(), ..Default::default() }, Driver { id: 2, name: "Pop Dan".into(), ..Default::default() }], ..Default::default() };
        attach(&mut sheet, &[&october, &november], &[]);
        let balta = &sheet.drivers[0];
        assert_eq!(balta.tachograph_name, "BALTA IONEL-STEFAN");
        assert_eq!(
            balta.tachograph,
            [
                TachographSpan { start: at("2026-10-31 20:00"), end: at("2026-10-31 21:40") },
                TachographSpan { start: at("2026-11-04 14:28"), end: at("2026-11-04 18:32") },
                TachographSpan { start: at("2026-11-08 23:42"), end: at("2026-11-09 03:39") },
            ],
            "a period past midnight ends the next day"
        );
        assert!(sheet.drivers[1].tachograph.is_empty() && sheet.drivers[1].tachograph_name.is_empty());
        // The report taken out of the app: nothing is left from it.
        attach(&mut sheet, &[], &[]);
        assert!(sheet.drivers[0].tachograph.is_empty() && sheet.drivers[0].tachograph_name.is_empty());
    }
}
