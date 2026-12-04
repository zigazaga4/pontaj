//! The hours a driver may work, set for him alone (the "⚙" next to a driver): how many hours in a week and how many in a month.
//! The list is in the settings ([`CatbSettings::driver_limits`]), so it holds for every month, past and future. A limit that
//! is not set follows the general rule: the week checks against `week_max_active_min` (40 h on trips), the month against the
//! monthly ceiling (8 h × the Mon–Fri days, holidays included).

use serde::{Deserialize, Serialize};

use super::config::CatbSettings;

/// The limits of one driver. The name is only for showing (the id is what the API knows him by).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct DriverLimit {
    pub id: i64,
    pub name: String,
    /// The most time on trips in a week of the checks (7 days from the 1st of the month), in minutes; `None` = the general one.
    pub week_max_min: Option<i32>,
    /// The most hours in the pontaj of a month, in minutes; `None` = the monthly ceiling of everybody.
    pub month_max_min: Option<i32>,
}

fn of(cfg: &CatbSettings, id: i64) -> Option<&DriverLimit> {
    cfg.driver_limits.iter().find(|limit| limit.id == id)
}

/// The weekly limit of the driver (0 = no check, like the general setting).
pub(super) fn week_max_min(cfg: &CatbSettings, id: i64) -> i32 {
    of(cfg, id).and_then(|limit| limit.week_max_min).unwrap_or(cfg.week_max_active_min).max(0)
}

/// The monthly ceiling of the driver: his own when it is set, otherwise `general` (none for a new employee).
pub(super) fn month_max_min(cfg: &CatbSettings, id: i64, general: Option<i32>) -> Option<i32> {
    of(cfg, id).and_then(|limit| limit.month_max_min).or(general).map(|min| min.max(0))
}

#[cfg(test)]
mod tests {
    use super::super::api::parse_time;
    use super::super::compute::recompute_driver;
    use super::super::model::*;
    use super::*;
    use crate::settings::Settings;

    fn limit(week_h: Option<i32>, month_h: Option<i32>) -> DriverLimit {
        DriverLimit { id: 1, name: "TEST".into(), week_max_min: week_h.map(|h| h * 60), month_max_min: month_h.map(|h| h * 60) }
    }

    fn settings(limits: Vec<DriverLimit>) -> Settings {
        let mut settings = Settings::default();
        settings.catb.fill_day = false;
        settings.catb.driver_limits = limits;
        settings
    }

    /// Days 1..=`days` of October 2026, each with two regular legs of 4 h: 8 h a day, all on trips.
    fn driver(days: u32, settings: &Settings) -> Driver {
        let mut trips = Vec::new();
        for d in 1..=days {
            let at = |h: u32| parse_time(&format!("2026-10-{d:02} {h:02}:00")).unwrap();
            trips.push(Trip { id: format!("a{d}"), kind: TripKind::Eco, from: "Constanta".into(), to: "Otopeni".into(), departure: at(5), arrival: Some(at(9)), ..Default::default() });
            trips.push(Trip { id: format!("b{d}"), kind: TripKind::Eco, from: "Otopeni".into(), to: "Constanta".into(), departure: at(9), arrival: Some(at(13)), ..Default::default() });
        }
        let mut driver = Driver { id: 1, name: "TEST".into(), trips, ..Default::default() };
        recompute_driver(&mut driver, 2026, 10, settings);
        driver
    }

    #[test]
    fn without_limits_of_his_own_a_driver_follows_the_general_rule() {
        let d = driver(5, &settings(vec![]));
        assert_eq!(d.cap_min, Some(176 * 60), "8 h × 22 Mon–Fri days of October 2026");
        assert_eq!(d.weeks[0].limit_active_min, 40 * 60);
        assert!(!d.weeks[0].too_long && d.totals.over_min == 0);

        // A limit for somebody else changes nothing for him.
        let mut other = limit(Some(10), Some(20));
        other.id = 2;
        let d = driver(5, &settings(vec![other]));
        assert_eq!((d.cap_min, d.weeks[0].limit_active_min), (Some(176 * 60), 40 * 60));
    }

    #[test]
    fn his_own_week_limit_is_what_the_weeks_are_checked_against() {
        // 5 days × 8 h = 40 h on trips: fine for 40 h, too much for 30 h.
        let d = driver(5, &settings(vec![limit(Some(30), None)]));
        assert_eq!(d.weeks[0].limit_active_min, 30 * 60);
        assert!(d.weeks[0].too_long);
        let text = &d.alerts.iter().find(|a| a.code == "week_hours").expect("a remark for the week").text;
        assert!(text.contains("40:00") && text.contains("30:00"), "{text}");
        assert_eq!(d.cap_min, Some(176 * 60), "the month keeps the general ceiling");

        // A higher limit of his own lets a week the general rule flags pass.
        let d = driver(6, &settings(vec![limit(Some(50), None)]));
        assert_eq!(d.weeks[0].active_min, 48 * 60);
        assert!(!d.weeks[0].too_long, "48 h ≤ 50 h");
    }

    #[test]
    fn his_own_month_limit_is_his_ceiling() {
        // 15 days × 8 h = 120 h, under 176 h but over a ceiling of his own of 100 h.
        let d = driver(15, &settings(vec![limit(None, Some(100))]));
        assert_eq!(d.cap_min, Some(100 * 60));
        assert_eq!(d.totals.over_min, 20 * 60);
        assert!(d.alerts.iter().any(|a| a.code == "over_cap" && a.text.contains("100:00")), "{:?}", d.alerts);
        assert!(!d.proposals.is_empty(), "days to take out are proposed against his ceiling");
        assert_eq!(d.weeks[0].limit_active_min, 40 * 60, "the week keeps the general limit");
    }

    #[test]
    fn zero_for_the_week_turns_his_weekly_check_off() {
        let d = driver(7, &settings(vec![limit(Some(0), None)]));
        assert!(!d.weeks[0].too_long);
        assert!(d.alerts.iter().all(|a| a.code != "week_hours"), "{:?}", d.alerts);
    }

    #[test]
    fn the_list_is_part_of_the_saved_settings_and_old_settings_have_none() {
        let old: CatbSettings = serde_json::from_str("{}").unwrap();
        assert!(old.driver_limits.is_empty());
        let mut cfg = CatbSettings::default();
        cfg.driver_limits = vec![limit(Some(30), None)];
        let json = serde_json::to_string(&cfg).unwrap();
        assert!(json.contains(r#""driverLimits":[{"id":1,"name":"TEST","weekMaxMin":1800,"monthMaxMin":null}]"#), "{json}");
        let again: CatbSettings = serde_json::from_str(&json).unwrap();
        assert_eq!(again.driver_limits, cfg.driver_limits);
    }
}
