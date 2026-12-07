//! Tauri shell: exposes the pontaj-core pipeline to the web UI.

use std::path::PathBuf;

use pontaj_core::timesheet::Group;
use pontaj_core::leave::LeavePlan;
use pontaj_core::{catb, combined, history, leave, pontaj_file, recompute, roster, Settings, Timesheet};
use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager};
use tauri_plugin_dialog::DialogExt;
use tauri_plugin_updater::UpdaterExt;

type CmdResult<T> = Result<T, String>;

fn settings_path(app: &AppHandle) -> CmdResult<PathBuf> {
    let dir = app.path().app_config_dir().map_err(|e| e.to_string())?;
    Ok(dir.join("setari.json"))
}

/// Runs blocking work (PDF parsing, dialogs, file IO) off the main thread.
async fn blocking<T: Send + 'static>(f: impl FnOnce() -> CmdResult<T> + Send + 'static) -> CmdResult<T> {
    tauri::async_runtime::spawn_blocking(f).await.map_err(|e| e.to_string())?
}

#[tauri::command]
fn load_settings(app: AppHandle) -> Settings {
    let saved = settings_path(&app).ok().and_then(|p| std::fs::read_to_string(p).ok()).and_then(|json| serde_json::from_str::<Settings>(&json).ok());
    let Some(saved) = saved else { return Settings::default() };
    // A migration may change the plan of somebody (see `Settings::migrated`): the months already saved follow it, on the days nobody typed on.
    let (before, version) = (saved.roster.clone(), saved.settings_version);
    let settings = saved.migrated();
    if settings.settings_version != version {
        if let Ok(dir) = roster_dir(&app) {
            let _ = roster::follow_plans(&dir, &before, &settings);
        }
        // Written at once, so the migration (and the months following it) happens only once.
        let _ = save_settings(app, settings.clone());
    }
    settings
}

#[tauri::command]
fn save_settings(app: AppHandle, settings: Settings) -> CmdResult<()> {
    let path = settings_path(&app)?;
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    let json = serde_json::to_string_pretty(&settings).map_err(|e| e.to_string())?;
    std::fs::write(path, json).map_err(|e| e.to_string())
}

#[tauri::command]
async fn pick_pdfs(app: AppHandle) -> CmdResult<Vec<String>> {
    blocking(move || {
        let files = app.dialog().file().set_title("Alege rapoartele de tahograf").add_filter("PDF", &["pdf", "PDF"]).blocking_pick_files();
        Ok(files
            .unwrap_or_default()
            .into_iter()
            .filter_map(|f| f.into_path().ok())
            .map(|p| p.to_string_lossy().into_owned())
            .collect())
    })
    .await
}

/// PDFs passed on the command line (`pontaj raport.pdf`), loaded at startup.
#[tauri::command]
fn startup_files() -> Vec<String> {
    std::env::args().skip(1).filter(|a| a.to_lowercase().ends_with(".pdf")).collect()
}

fn history_dir(app: &AppHandle) -> CmdResult<PathBuf> {
    Ok(app.path().app_data_dir().map_err(|e| e.to_string())?.join("pdf"))
}

/// Reads PDFs; with `previous` they are added to the existing timesheet. PDFs of a month that was read before are added to
/// that month, and the result is kept (see `history`), so the month is there the next time the app opens.
#[tauri::command]
async fn parse_pdfs(app: AppHandle, paths: Vec<String>, settings: Settings, previous: Option<Timesheet>) -> CmdResult<Timesheet> {
    blocking(move || history::add_pdfs(&history_dir(&app)?, previous, &paths, &settings).map_err(|e| e.to_string())).await
}

/// The months read from PDFs and kept on this computer, newest first.
#[tauri::command]
async fn pdf_months(app: AppHandle) -> CmdResult<Vec<history::SavedMonth>> {
    blocking(move || Ok(history::list(&history_dir(&app)?))).await
}

/// A kept month (calculated again with the current settings), or nothing when it was never read.
#[tauri::command]
async fn pdf_open(app: AppHandle, year: i32, month: u32, settings: Settings) -> CmdResult<Option<Timesheet>> {
    blocking(move || history::open(&history_dir(&app)?, year, month, &settings).map_err(|e| e.to_string())).await
}

/// Keeps the timesheet on screen, with the edits made so far.
#[tauri::command]
async fn pdf_save(app: AppHandle, timesheet: Timesheet) -> CmdResult<()> {
    blocking(move || history::save(&history_dir(&app)?, &timesheet).map_err(|e| e.to_string())).await
}

/// Forgets a kept month.
#[tauri::command]
async fn pdf_delete(app: AppHandle, year: i32, month: u32) -> CmdResult<()> {
    blocking(move || history::remove(&history_dir(&app)?, year, month).map_err(|e| e.to_string())).await
}

#[tauri::command]
fn recalculate(mut timesheet: Timesheet, settings: Settings) -> Timesheet {
    recompute(&mut timesheet, &settings);
    timesheet
}

/// Takes one PDF out of the month on screen: the rows read from it go away, what was typed by hand stays.
#[tauri::command]
fn remove_pdf(mut timesheet: Timesheet, source: String, settings: Settings) -> Timesheet {
    pontaj_core::timesheet::remove_source(&mut timesheet, &source, &settings);
    timesheet
}

/// Asks where to save an Excel file (Downloads by default). `None` when the person cancels.
fn ask_xlsx_path(app: &AppHandle, file_name: String) -> Option<PathBuf> {
    let mut dialog = app.dialog().file().set_title("Salvează pontajul").set_file_name(file_name).add_filter("Excel", &["xlsx"]);
    if let Ok(dir) = app.path().download_dir() {
        dialog = dialog.set_directory(dir);
    }
    let path = dialog.blocking_save_file().and_then(|p| p.into_path().ok())?;
    Some(if path.extension().is_some_and(|e| e.eq_ignore_ascii_case("xlsx")) { path } else { path.with_extension("xlsx") })
}

/// The one Excel file of a month: the tachograph month (the one on the screen when it is this month, else the one kept on this
/// computer from earlier PDFs), Categoria B and the office, garage and city staff as they are saved on this computer. Asks where
/// to save and returns the chosen path.
#[tauri::command]
async fn export_all(app: AppHandle, timesheet: Option<Timesheet>, year: i32, month: u32, settings: Settings) -> CmdResult<Option<String>> {
    blocking(move || {
        let (tachograph, catb_sheet, staff) = month_lists(&app, timesheet, year, month, &settings)?;
        let parts = combined::Parts { year, month, tachograph: tachograph.as_ref(), catb: catb_sheet.as_ref(), staff };
        let Some(path) = ask_xlsx_path(&app, combined::suggested_file_name(&parts, &settings)) else { return Ok(None) };
        combined::write_xlsx(&parts, &settings, &path).map_err(|e| e.to_string())?;
        Ok(Some(path.to_string_lossy().into_owned()))
    })
    .await
}

/// What the file of a month is made of: the tachograph month (the one on the screen when it is this month, else the one kept on
/// this computer), Categoria B and the office, garage and city staff as they are saved.
fn month_lists(app: &AppHandle, timesheet: Option<Timesheet>, year: i32, month: u32, settings: &Settings) -> CmdResult<(Option<Timesheet>, Option<catb::Sheet>, Vec<pontaj_core::timesheet::Employee>)> {
    let tachograph = match timesheet.filter(|t| (t.year, t.month) == (year, month)) {
        Some(on_screen) => Some(on_screen),
        None => history::open(&history_dir(app)?, year, month, settings).map_err(|e| e.to_string())?,
    };
    let catb_sheet = open_catb(app, year, month, settings)?;
    let staff = roster::open_employees(&roster_dir(app)?, year, month, settings).map_err(|e| e.to_string())?;
    Ok((tachograph, catb_sheet, staff))
}

/// The people of the file of a month: each row with the names it is made of, and the rows that could be one person.
#[derive(Serialize)]
struct MonthPeople {
    rows: Vec<combined::Row>,
    alike: Vec<(combined::Origin, combined::Origin)>,
}

/// The settings with two names linked as one person (see `pontaj_core::people`).
#[tauri::command]
fn people_link(mut settings: Settings, a: String, b: String) -> Settings {
    pontaj_core::people::link(&mut settings.same_people, &a, &b);
    settings
}

/// The settings with a name taken out of the person it was linked to.
#[tauri::command]
fn people_unlink(mut settings: Settings, name: String) -> Settings {
    pontaj_core::people::unlink(&mut settings.same_people, &name);
    settings
}

/// Who is in the file of a month (for linking the names of one person); no Excel is written.
#[tauri::command]
async fn month_people(app: AppHandle, timesheet: Option<Timesheet>, year: i32, month: u32, settings: Settings) -> CmdResult<MonthPeople> {
    blocking(move || {
        let (tachograph, catb_sheet, staff) = month_lists(&app, timesheet, year, month, &settings)?;
        let parts = combined::Parts { year, month, tachograph: tachograph.as_ref(), catb: catb_sheet.as_ref(), staff };
        let rows = combined::rows(&parts, &settings);
        let alike = combined::alike_rows(&rows);
        Ok(MonthPeople { rows, alike })
    })
    .await
}

// ---- Office, garage and city: the hours follow a plan (8 hours on weekdays, 12 hours two days on and two off) ----

fn roster_dir(app: &AppHandle) -> CmdResult<PathBuf> {
    Ok(app.path().app_data_dir().map_err(|e| e.to_string())?.join("roster"))
}

/// The month of a group: what the office saved laid over what the plans say (the list of people is in the settings).
#[tauri::command]
async fn roster_open(app: AppHandle, group: Group, year: i32, month: u32, settings: Settings) -> CmdResult<Timesheet> {
    blocking(move || roster::open(&roster_dir(&app)?, group, year, month, &settings).map_err(|e| e.to_string())).await
}

#[tauri::command]
async fn roster_save(app: AppHandle, group: Group, sheet: Timesheet) -> CmdResult<()> {
    blocking(move || roster::save(&roster_dir(&app)?, group, &sheet).map_err(|e| e.to_string())).await
}

/// Puts one person's days back as his plan says (after the plan changed, or to drop what was typed on his days).
#[tauri::command]
fn roster_regenerate(mut timesheet: Timesheet, name: String, settings: Settings) -> Timesheet {
    roster::regenerate(&mut timesheet, &name, &settings.roster, &settings);
    timesheet
}

/// A person's shift cycle was moved (a move added or taken back, from the day of `moved`): the saved months bring the days nobody
/// typed on, from that day on, in line with the new cycle. `before` is the person as he was, the settings hold him as he is now.
#[tauri::command]
async fn roster_move_cycle(app: AppHandle, before: roster::StaffMember, moved: roster::ShiftMove, settings: Settings) -> CmdResult<()> {
    blocking(move || roster::move_cycle(&roster_dir(&app)?, &before, moved.from, &settings).map_err(|e| e.to_string())).await
}

// ---- Categoria B: drivers' trips from the ALT API ----

fn catb_dir(app: &AppHandle) -> CmdResult<PathBuf> {
    Ok(app.path().app_data_dir().map_err(|e| e.to_string())?.join("catb"))
}

/// A saved month ready to show (the same for the screen and for the Excel file), or nothing when it was never downloaded.
fn open_catb(app: &AppHandle, year: i32, month: u32, settings: &Settings) -> CmdResult<Option<catb::Sheet>> {
    let dir = catb_dir(app)?;
    let mut sheet = catb::store::load(&dir, year, month).map_err(|e| e.to_string())?;
    if let Some(sheet) = &mut sheet {
        attach_tachograph(app, sheet, settings);
        // A month downloaded before the days around it were kept still gets the drives between months: the months
        // saved beside it have exactly those trips. The drivers taken out of the pontaj stay out of every month.
        let (previous, next) = catb::store::load_around(&dir, year, month);
        catb::open_saved(sheet, previous, next, settings);
    }
    Ok(sheet)
}

/// Gives the drivers of a Categoria B month what the tachograph reports kept on this computer show for them (the month and the
/// ones beside it): a drive the card explains (a Sprinter to Otopeni) is not made up. Done on every opening and download, so
/// reports read days later, and the months already saved, set themselves right. The sheet must be recomputed after it.
fn attach_tachograph(app: &AppHandle, sheet: &mut catb::Sheet, settings: &Settings) {
    let Ok(dir) = history_dir(app) else { return };
    let (year, month) = (sheet.year, sheet.month);
    let around = [if month == 1 { (year - 1, 12) } else { (year, month - 1) }, (year, month), if month == 12 { (year + 1, 1) } else { (year, month + 1) }];
    let months: Vec<Timesheet> = around.into_iter().filter_map(|(y, m)| history::open(&dir, y, m, settings).ok().flatten()).collect();
    catb::attach_tachograph(sheet, &months.iter().collect::<Vec<_>>(), &settings.same_people);
}

/// The months saved on this computer, newest first.
#[tauri::command]
fn catb_months(app: AppHandle) -> CmdResult<Vec<(i32, u32)>> {
    Ok(catb::store::list(&catb_dir(&app)?))
}

/// A saved month (recomputed with the current settings), or nothing when it was never downloaded.
#[tauri::command]
async fn catb_open(app: AppHandle, year: i32, month: u32, settings: Settings) -> CmdResult<Option<catb::Sheet>> {
    blocking(move || open_catb(&app, year, month, &settings)).await
}

/// The network half of a download: asks the API for the month and gives the rows back, merging nothing. The screen merges
/// them (`catb_merge`) into the sheet as it is at that moment, so a quiet refresh never overwrites an edit made meanwhile.
#[tauri::command]
async fn catb_download(year: i32, month: u32, settings: Settings) -> CmdResult<catb::api::Parsed> {
    blocking(move || catb::api::fetch_month(&settings.catb, year, month).map_err(|e| e.to_string())).await
}

/// The check for new employees: who drove in the three months before the month (see `catb::newcomers`). The screen puts the
/// answer into the open sheet and recomputes it.
#[tauri::command]
async fn catb_known_before(year: i32, month: u32, settings: Settings) -> CmdResult<catb::KnownBefore> {
    blocking(move || catb::newcomers::check(&settings.catb, year, month).map_err(|e| e.to_string())).await
}

/// Puts the answer of `catb_known_before` into the sheet (only when it is for this very month) and recomputes it.
#[tauri::command]
async fn catb_remember_known(mut sheet: catb::Sheet, known: catb::KnownBefore, settings: Settings) -> catb::Sheet {
    catb::newcomers::remember(&mut sheet, known);
    catb::recompute(&mut sheet, &settings);
    sheet
}

/// The other half: puts rows from `catb_download` into the open sheet (nothing is saved here; the screen saves).
#[tauri::command]
async fn catb_merge(app: AppHandle, sheet: Option<catb::Sheet>, parsed: catb::api::Parsed, year: i32, month: u32, settings: Settings) -> CmdResult<catb::Sheet> {
    blocking(move || {
        let mut sheet = catb::merge_download(sheet, year, month, &parsed, &settings);
        // The reports of the tachograph read since the month was opened (and the drivers new in this download) count at once.
        attach_tachograph(&app, &mut sheet, &settings);
        catb::recompute(&mut sheet, &settings);
        Ok(sheet)
    })
    .await
}

#[tauri::command]
async fn catb_recalculate(mut sheet: catb::Sheet, settings: Settings) -> catb::Sheet {
    catb::recompute(&mut sheet, &settings);
    sheet
}

/// After an edit of one driver only that driver is recomputed (the whole month would be a lot to send each time).
#[tauri::command]
fn catb_recalculate_driver(mut driver: catb::Driver, year: i32, month: u32, settings: Settings) -> catb::Driver {
    catb::recompute_driver(&mut driver, year, month, &settings);
    driver
}

/// The "Rezolvă suprapunerea" button: moves the times of the two overlapping trips and returns the driver with a sentence about it.
#[tauri::command]
fn catb_resolve_overlap(driver: catb::Driver, prev: String, next: String, year: i32, month: u32, settings: Settings) -> CmdResult<catb::Resolved> {
    catb::resolve_overlap(driver, &prev, &next, year, month, &settings).map_err(|e| e.to_string())
}

/// The move buttons of a drive made by the app: shifts it by whole days (negative = earlier) and returns the recomputed driver.
#[tauri::command]
fn catb_move_trip(driver: catb::Driver, trip: String, days: i32, year: i32, month: u32, settings: Settings) -> CmdResult<catb::Driver> {
    catb::move_transfer(driver, &trip, days, year, month, &settings).map_err(|e| e.to_string())
}

/// "Reglează după Excel": asks for an Excel file of this month that was changed outside the app and gives back the sheet
/// with the hours of that file (and a report of what changed, what could not and who is not in the file). Nothing is saved:
/// the screen shows the report first and saves only when the office confirms. `None` = no file chosen.
#[tauri::command]
async fn catb_reconcile(app: AppHandle, sheet: catb::Sheet, settings: Settings) -> CmdResult<Option<catb::reconcile::Reconciled>> {
    blocking(move || {
        let Some(file) = app.dialog().file().set_title("Alege Excel-ul după care se reglează orele").add_filter("Excel", &["xlsx", "XLSX"]).blocking_pick_file() else {
            return Ok(None);
        };
        let path = file.into_path().map_err(|e| e.to_string())?;
        let file = pontaj_file::read(&path).map_err(|e| e.to_string())?;
        catb::reconcile::reconcile(&sheet, &file, &settings).map(Some).map_err(|e| e.to_string())
    })
    .await
}

#[tauri::command]
async fn catb_save(app: AppHandle, sheet: catb::Sheet) -> CmdResult<()> {
    blocking(move || catb::store::save(&catb_dir(&app)?, &sheet).map_err(|e| e.to_string())).await
}

/// A planned leave taken back: the days it marked in the saved months (Categoria B, or the staff of its group) are put back as
/// they were. The screen calls this before it removes the plan from the settings, then opens the month again.
#[tauri::command]
async fn leaves_strip(app: AppHandle, plan: LeavePlan, settings: Settings) -> CmdResult<()> {
    blocking(move || leave::strip_saved(&plan, &roster_dir(&app)?, &catb_dir(&app)?, &settings).map_err(|e| e.to_string())).await
}

/// Opens a file with the system's default application (Excel, Numbers...).
#[tauri::command]
fn open_file(path: String) -> CmdResult<()> {
    #[cfg(target_os = "macos")]
    let mut cmd = std::process::Command::new("open");
    // `explorer <file>` opens the default app and, unlike `cmd /C start`, is
    // not tripped up by `&` or spaces in the path.
    #[cfg(target_os = "windows")]
    let mut cmd = std::process::Command::new("explorer");
    #[cfg(all(unix, not(target_os = "macos")))]
    let mut cmd = std::process::Command::new("xdg-open");
    cmd.arg(&path).spawn().map(|_| ()).map_err(|e| e.to_string())
}

// ---- Updates: the app looks for a newer release on GitHub (see `plugins.updater` in tauri.conf.json) ----

#[derive(Serialize)]
struct UpdateInfo {
    version: String,
    notes: Option<String>,
}

#[derive(Clone, Serialize)]
struct UpdateProgress {
    downloaded: u64,
    total: Option<u64>,
}

#[tauri::command]
fn app_version(app: AppHandle) -> String {
    app.package_info().version.to_string()
}

/// The newer release, if there is one. No network or no published release comes back as an error string.
#[tauri::command]
async fn check_update(app: AppHandle) -> CmdResult<Option<UpdateInfo>> {
    let update = app.updater().map_err(|e| e.to_string())?.check().await.map_err(|e| e.to_string())?;
    Ok(update.map(|u| UpdateInfo { version: u.version, notes: u.body }))
}

/// Downloads the newer release (emitting `update-progress`), installs it and restarts the app.
#[tauri::command]
async fn install_update(app: AppHandle) -> CmdResult<()> {
    let Some(update) = app.updater().map_err(|e| e.to_string())?.check().await.map_err(|e| e.to_string())? else {
        return Ok(());
    };
    let mut downloaded: u64 = 0;
    let progress = app.clone();
    update
        .download_and_install(
            move |chunk, total| {
                downloaded += chunk as u64;
                let _ = progress.emit("update-progress", UpdateProgress { downloaded, total });
            },
            || {},
        )
        .await
        .map_err(|e| e.to_string())?;
    app.restart()
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .invoke_handler(tauri::generate_handler![
            load_settings,
            save_settings,
            pick_pdfs,
            startup_files,
            parse_pdfs,
            pdf_months,
            pdf_open,
            pdf_save,
            pdf_delete,
            recalculate,
            remove_pdf,
            export_all,
            month_people,
            people_link,
            people_unlink,
            roster_open,
            roster_save,
            roster_regenerate,
            roster_move_cycle,
            catb_months,
            catb_open,
            catb_download,
            catb_known_before,
            catb_remember_known,
            catb_merge,
            catb_recalculate,
            catb_recalculate_driver,
            catb_resolve_overlap,
            catb_move_trip,
            catb_reconcile,
            catb_save,
            leaves_strip,
            open_file,
            app_version,
            check_update,
            install_update
        ])
        .run(tauri::generate_context!())
        .expect("eroare la pornirea aplicației");
}
