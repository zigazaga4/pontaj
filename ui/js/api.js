// Thin wrappers around the Rust commands (src-tauri/src/lib.rs).
const invoke = (cmd, args) => window.__TAURI__.core.invoke(cmd, args);

export const api = {
  loadSettings: () => invoke("load_settings"),
  saveSettings: (settings) => invoke("save_settings", { settings }),
  pickPdfs: () => invoke("pick_pdfs"),
  startupFiles: () => invoke("startup_files"),
  // `previous` (the sheet on screen) lets new PDFs be added without losing edits. The result is kept by month.
  parsePdfs: (paths, settings, previous) => invoke("parse_pdfs", { paths, settings, previous }),
  // The months read from PDFs stay on this computer: { year, month, drivers, files, worked, broken }, newest first.
  pdfMonths: () => invoke("pdf_months"),
  pdfOpen: (year, month, settings) => invoke("pdf_open", { year, month, settings }),
  pdfSave: (timesheet) => invoke("pdf_save", { timesheet }),
  pdfDelete: (year, month) => invoke("pdf_delete", { year, month }),
  recalculate: (timesheet, settings) => invoke("recalculate", { timesheet, settings }),
  /** The month without one of its PDFs (by file name): the rows read from it go away, what was typed by hand stays. */
  removePdf: (timesheet, source, settings) => invoke("remove_pdf", { timesheet, source, settings }),
  /** The one Excel file of a month: the tachograph sheet on screen (or null), Categoria B and the staff as saved. Resolves with the path, or null when cancelled. */
  exportAll: (timesheet, year, month, settings) => invoke("export_all", { timesheet, year, month, settings }),
  /** Who is in the file of a month: { rows: [{ name, origins: [{ name, group }] }], alike: [[origin, origin]] } (rows that could be one person). */
  monthPeople: (timesheet, year, month, settings) => invoke("month_people", { timesheet, year, month, settings }),
  /** The settings with two names linked as one person / with a name taken out of its link. */
  peopleLink: (settings, a, b) => invoke("people_link", { settings, a, b }),
  peopleUnlink: (settings, name) => invoke("people_unlink", { settings, name }),
  // Birou, Garaj, Oraș: `group` is "office", "garage" or "city". The people and their plans are in the settings.
  rosterOpen: (group, year, month, settings) => invoke("roster_open", { group, year, month, settings }),
  rosterSave: (group, sheet) => invoke("roster_save", { group, sheet }),
  /** One person's days put back as his plan says; resolves with the recomputed sheet. */
  rosterRegenerate: (timesheet, name, settings) => invoke("roster_regenerate", { timesheet, name, settings }),
  /** A person's shift cycle was moved from `moved.from`: the saved months follow it on the days nobody typed on. `before` = the person as he was; the settings hold him as he is now. */
  rosterMoveCycle: (before, moved, settings) => invoke("roster_move_cycle", { before, moved, settings }),
  openFile: (path) => invoke("open_file", { path }),
  // Categoria B: the months are saved on this computer, so reopening one needs no download.
  catbMonths: () => invoke("catb_months"),
  catbOpen: (year, month, settings) => invoke("catb_open", { year, month, settings }),
  /** Asks the API for the month (the network half; nothing is merged). Resolves with the rows for `catbMerge`. */
  catbDownload: (year, month, settings) => invoke("catb_download", { year, month, settings }),
  /** Puts the rows of `catbDownload` into `sheet` (the API's version replaces its data; the office's changes stay). */
  catbMerge: (sheet, parsed, year, month, settings) => invoke("catb_merge", { sheet, parsed, year, month, settings }),
  catbRecalculate: (sheet, settings) => invoke("catb_recalculate", { sheet, settings }),
  /** New employees: who drove in the three months before the month, from the API (the network half). */
  catbKnownBefore: (year, month, settings) => invoke("catb_known_before", { year, month, settings }),
  /** Puts the answer of `catbKnownBefore` into `sheet` and recomputes it (the drivers not in it are new employees). */
  catbRememberKnown: (sheet, known, settings) => invoke("catb_remember_known", { sheet, known, settings }),
  /** After an edit only that driver is sent and recomputed. */
  catbRecalculateDriver: (driver, year, month, settings) => invoke("catb_recalculate_driver", { driver, year, month, settings }),
  /** Moves the times of two overlapping trips so that they no longer overlap; resolves with { driver, summary }. */
  catbResolveOverlap: (driver, prev, next, year, month, settings) => invoke("catb_resolve_overlap", { driver, prev, next, year, month, settings }),
  /** Moves a drive made by the app by whole days (negative = earlier); resolves with the recomputed driver. */
  catbMoveTrip: (driver, trip, days, year, month, settings) => invoke("catb_move_trip", { driver, trip, days, year, month, settings }),
  /** "Reglează după Excel": asks for a file, gives back { sheet, report } with the hours of the file (nothing saved), or null when no file was chosen. */
  catbReconcile: (sheet, settings) => invoke("catb_reconcile", { sheet, settings }),
  catbSave: (sheet) => invoke("catb_save", { sheet }),
  /** A planned leave taken back: the days it marked in the saved months go back as they were (call before removing it from the settings). */
  leavesStrip: (plan, settings) => invoke("leaves_strip", { plan, settings }),
  appVersion: () => invoke("app_version"),
  /** { version, notes } of a newer release, or null. Rejects when GitHub cannot be reached. */
  checkUpdate: () => invoke("check_update"),
  /** Downloads and installs the newer release; the app restarts when it is done. */
  installUpdate: () => invoke("install_update"),
};

/** Calls `handler({ downloaded, total })` while an update downloads. */
export function onUpdateProgress(handler) {
  window.__TAURI__.event.listen("update-progress", (e) => handler(e.payload));
}

/** Subscribes to native file drag & drop. `handlers`: { enter, leave, drop(paths) }. */
export function onFileDrop(handlers) {
  const { listen } = window.__TAURI__.event;
  listen("tauri://drag-enter", () => handlers.enter?.());
  listen("tauri://drag-leave", () => handlers.leave?.());
  listen("tauri://drag-drop", (e) => handlers.drop?.(e.payload?.paths ?? []));
}
