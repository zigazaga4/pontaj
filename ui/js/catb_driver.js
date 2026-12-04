// Categoria B — one driver: his trips, the waiting between them and what the office decided, all editable.
// The view is drawn again after every edit (the sheet is recomputed in Rust); inputs carry `data-key` so the
// controller can put the cursor back where it was.
import { h } from "./dom.js";
import { showDialog } from "./dialog.js";
import { LEAVE_TYPES, boundInput } from "./table.js";
import { flaggedWeeks, weeksBody } from "./catb_weeks.js";
import { duration, formatWhen, hhmm, hoursText, isoAt, isoClock, isoDate, lei, longDate, parseHm, parseHours, shortDate, signed, spanText, weekdayName } from "./time.js";

export const KIND_LABELS = { eco: "Eco", private: "Privată", vip: "VIP", bus: "Autocar", passenger: "Pasager", transfer: "Deplasare", tachograph: "Tahograf" };
const TACHOGRAPH_HINT = "Drumul dintre două curse este pe tahograf (de exemplu cu un Sprinter, categoria D), cu orele de pe card: de aceea aplicația nu a mai adăugat o deplasare. Se pontează din tahograf, aici nu se numără. Apare singur când raportul de tahograf al lunii este în aplicație.";
const GENERATED_HINT = "Adăugată de aplicație: șoferul a ajuns într-un loc și următoarea cursă pleacă din altul (Otopeni la un capăt), iar drumul ăsta nu apare în API (a mers cu mașina goală sau ca pasager). Se numără ca o cursă regulată. Poți schimba orele și locurile, o poți muta cu o zi înainte sau după (și o pui la loc) sau o poți scoate cu ✕.";
// The only two things a wait between regular trips can be: waiting at Otopeni (counts) or a break (counts nothing).
const PAUSE_CHOICES = [
  ["station", "Staționare"],
  ["rest", "Pauză"],
];
const PAUSE_BADGES = { normal: "Staționare", rest: "Pauză", overlap: "Suprapunere" };
// The kinds of leave a day without any trip can be: see LEAVE_TYPES in table.js (code of the timesheet, name).
export { LEAVE_TYPES };
export const leaveName = (code) => LEAVE_TYPES.find(([c]) => c === code)?.[1] ?? code;

const STATION_NOT_COUNTED = "Staționarea nu intră în orele de lucru (nici în Excel): se arată doar ca informație și se plătește după regula ei (primele ore sunt incluse în preț).";

/** Staționare as it counts now: chosen by the office, or by the rules (waiting at Otopeni). */
const isStation = (pause) => pause.state === "stayed" || (pause.state === "auto" && pause.kind === "normal");

/** What the row is: "overlap", "normal" (staționare) or "rest" (pauză). Follows the office's choice, not only the rules. */
const pauseClass = (pause) => (pause.kind === "overlap" ? "overlap" : isStation(pause) ? "normal" : "rest");

/** One sentence under the pause: whether it counts in the hours, and what the choice changes. */
function pauseHint(pause) {
  if (pause.kind === "overlap") return "Sosirea e doar estimată (plecarea + durata fixă a traseului), plecările sunt reale. Apasă „Rezolvă suprapunerea” ca aplicația să mute orele celor două curse, sau corectează-le tu.";
  if (isStation(pause)) {
    return pause.state === "stayed"
      ? "Ai ales staționare: toată pauza de mai sus se arată ca staționare (sau scrie tu orele). Nu intră în orele de lucru; contează doar la plată."
      : "Staționare la Otopeni: așteptarea dintre cele două curse (sau scrie tu orele). Nu intră în orele de lucru; contează doar la plată.";
  }
  return pause.state === "off"
    ? "Ai ales pauză: nu se numără nimic din ea și nu se plătește."
    : "Pauză: nu se numără și nu se plătește (stă acasă, are o pauză lungă sau a fost în excursie între curse). Staționarea e doar la Otopeni; dacă a stat totuși acolo, alege „Staționare”.";
}

/** Pauses whose optional fields (hours, note) were opened by hand although nothing was decided yet. */
const opened = new Set();
const NO_TARIFF = "fără tarif";
/** Why a driver is tagged "nou" (`Driver.newHire`, see `catb::newcomers` in Rust). */
export const NEW_HIRE_TITLE = "Angajat nou: nu are nicio cursă în cele 3 luni dinainte (verificat automat din API la pornirea aplicației). Norma lunii se socotește de la data la care a început să lucreze (prima zi cu curse): 8 ore × zilele luni–vineri de atunci până la sfârșitul lunii; zilele dinainte nu sunt ale lui. În Excel e marcat „ANGAJAT NOU”.";

// ---------------------------------------------------------------------------------------------------------------------
// Changes to a driver (plain data; the caller recomputes in Rust afterwards)
// ---------------------------------------------------------------------------------------------------------------------

const emptyPauseEdit = (e) => e.state === "auto" && e.hours == null && !e.note;

/** Sets what the office decided about the pause between two trips; an edit that says nothing is dropped. */
export function setPause(driver, pause, patch) {
  let edit = driver.pauseEdits.find((e) => e.prev === pause.prev && e.next === pause.next);
  if (!edit) {
    edit = { prev: pause.prev, next: pause.next, state: "auto", hours: null, note: "" };
    driver.pauseEdits.push(edit);
  }
  Object.assign(edit, patch);
  if (emptyPauseEdit(edit)) driver.pauseEdits.splice(driver.pauseEdits.indexOf(edit), 1);
}

/** What the API says is the reference: typing the same value again undoes the edit. */
function setTripField(trip, field, value, original) {
  trip.edit[field] = value === original || value === "" ? null : value;
}

/** A proposal takes its whole day out of the pontaj (the waiting is not in the hours, so there is nothing else to shorten). */
export function applyProposal(driver, proposal) {
  if (!driver.excludedDays.includes(proposal.date)) driver.excludedDays.push(proposal.date);
}

export function toggleDay(driver, date) {
  const at = driver.excludedDays.indexOf(date);
  if (at >= 0) driver.excludedDays.splice(at, 1);
  else driver.excludedDays.push(date);
}

/** Marks days (free days: no trip at all) as leave of the kind `code`; `null` takes the leave off again. */
export function setLeave(driver, dates, code) {
  driver.leaves ??= {};
  for (const date of dates) {
    if (code) driver.leaves[date] = code;
    else delete driver.leaves[date];
  }
}

/**
 * What the office decides about a day of leave on which a trip arrived (see `driver.leaveConflicts`): he worked that day (the
 * leave goes, the trips count) or he did not (the trips leave the pontaj, as with ✕; the leave stays and counts).
 */
export function resolveLeaveConflict(driver, conflict, worked) {
  if (worked) {
    delete driver.leaves?.[conflict.date];
    return;
  }
  for (const id of conflict.trips) {
    const at = driver.trips.findIndex((trip) => trip.id === id);
    if (at < 0) continue;
    if (driver.trips[at].manual) driver.trips.splice(at, 1);
    else driver.trips[at].edit.removed = true;
  }
}

/** The free days (sorted ISO dates) as runs of consecutive calendar days: [[6th, 7th, 8th], [10th]]. */
export function freeRuns(freeDays) {
  const runs = [];
  for (const date of [...freeDays].sort()) {
    const last = runs.at(-1)?.at(-1);
    if (last && Date.parse(`${date}T00:00:00Z`) - Date.parse(`${last}T00:00:00Z`) === 86400000) runs.at(-1).push(date);
    else runs.push([date]);
  }
  return runs;
}

// ---------------------------------------------------------------------------------------------------------------------
// Small pieces
// ---------------------------------------------------------------------------------------------------------------------

/** A bound input that already shows its value. */
function bound(options) {
  const binding = boundInput(options);
  binding.update();
  return binding.el;
}

function alertList(alerts) {
  return h("ul", { class: "alerts" }, alerts.map((a) => h("li", { class: `alert level-${a.level}` }, a.text)));
}

export const chip = (label, value, { title, tone, onclick } = {}) => h("div", { class: `chip ${tone ?? ""} ${onclick ? "clickable" : ""}`, title, onclick }, h("small", {}, label), h("b", {}, value));

function priceInput(trip, edit) {
  return bound({
    className: "price",
    dataset: { key: `price:${trip.id}` },
    get: () => trip,
    format: (t) => (t.eff.priceNote === NO_TARIFF ? "" : String(t.eff.price)),
    parse: (text) => {
      const value = text.trim().replace(",", ".");
      if (value === "") return null;
      const n = Number(value);
      return Number.isFinite(n) && n >= 0 ? n : undefined;
    },
    classes: (t) => (t.eff.priceNote === NO_TARIFF ? "warn" : t.edit.price != null ? "manual" : ""),
    title: (t) => `${t.eff.priceNote}${t.edit.price != null ? " · scrie gol ca să revii la tariful din listă" : ""}`,
    placeholder: "?",
    commit: (price) => edit((d) => (d.trips.find((x) => x.id === trip.id).edit.price = price)),
  });
}

function placeInput(trip, side, edit) {
  return bound({
    className: "place",
    dataset: { key: `${side}:${trip.id}` },
    list: "catb-places",
    get: () => trip,
    format: (t) => t.eff[side],
    parse: (text) => text.trim(),
    classes: (t) => (t.edit[side] != null ? "manual" : ""),
    title: (t) => (t.edit[side] != null ? `Din API: ${t[side]}` : ""),
    commit: (text) => edit((d) => setTripField(d.trips.find((x) => x.id === trip.id), side, text, trip[side])),
  });
}

/** Departure or arrival, typed as a time of day: the date stays, an arrival before the departure is the next day. */
function timeInput(trip, side, edit) {
  const effective = (t) => t.eff[side];
  return bound({
    className: "clock",
    dataset: { key: `${side === "departure" ? "dep" : "arr"}:${trip.id}` },
    maxlength: 5,
    placeholder: "–",
    get: () => trip,
    format: (t) => isoClock(effective(t)),
    parse: (text) => {
      const min = parseHm(text);
      return Number.isNaN(min) ? undefined : min;
    },
    classes: (t) => (t.edit[side] != null ? "manual" : ""),
    title: (t) => (t.edit[side] != null ? `Din API: ${isoClock(t[side]) || "necunoscut"}` : side === "arrival" ? "Ora sosirii. Gol = necunoscută." : ""),
    commit: (min) =>
      edit((d) => {
        const target = d.trips.find((x) => x.id === trip.id);
        const departure = target.edit.departure ?? target.departure;
        let value = null;
        if (min !== null) {
          value = isoAt(isoDate(departure), min);
          if (side === "arrival" && value <= departure) value = isoAt(isoDate(departure), min + 1440);
        }
        setTripField(target, side, value, target[side]);
      }),
  });
}

// ---------------------------------------------------------------------------------------------------------------------
// Rows
// ---------------------------------------------------------------------------------------------------------------------

/** "CT-22-XDD · VITO · 8 locuri": the car as the API describes it (model and seats are what tell a category D vehicle). */
function carText(trip) {
  const parts = [trip.car, trip.carModel, trip.carSeats > 0 ? `${trip.carSeats} locuri` : ""];
  return parts.filter(Boolean).join(" · ");
}

/** "cu o zi înainte" / "cu 2 zile după": how far a drive made by the app was moved from where the rules put it. */
function movedText(days) {
  const count = Math.abs(days);
  return `${count === 1 ? "cu o zi" : `cu ${count} zile`} ${days < 0 ? "înainte" : "după"}`;
}

/**
 * The buttons of a drive made by the app: one day earlier, one day later, and back to where the rules put it (shown only once
 * it was moved). Rust keeps the drive inside the month and says so when a move would take it out.
 */
function moveControls(trip, moveTrip) {
  const moved = trip.movedDays ?? 0;
  return h("div", { class: "move-ctl" },
    h("button", { class: "btn small ghost", type: "button", title: "Mută deplasarea cu o zi înainte, în ziua dinainte (aceeași oră)", onclick: () => moveTrip(trip, -1) }, "◀ −1 zi"),
    h("button", { class: "btn small ghost", type: "button", title: "Mută deplasarea cu o zi după, în ziua următoare (aceeași oră)", onclick: () => moveTrip(trip, 1) }, "+1 zi ▶"),
    moved ? h("button", { class: "btn small", type: "button", title: `Pune deplasarea la loc (era mutată ${movedText(moved)})`, onclick: () => moveTrip(trip, -moved) }, "↺ la loc") : null);
}

/**
 * The way back of a trip to Otopeni that leaves after midnight (or after a staționare over midnight) is counted on the day of
 * the trip before it: it stays listed on the day it really leaves, while the hours, the night and the intervals go to the day of
 * the way there in the Excel. This line says on which day it is counted.
 */
function sameShiftNote(trip) {
  const leaves = trip.eff.departure ? isoDate(trip.eff.departure) : null;
  if (!trip.eff.workDay || !leaves || leaves === trip.eff.workDay) return null;
  return h("small", { class: "moved-note", title: "Este cursa de întoarcere a cursei dinainte: după ceas pleacă în ziua următoare, dar în Excel cursa de venire se trece mereu pe ziua cursei de plecare." },
    `(în Excel se trece pe ziua cursei de plecare, ${shortDate(trip.eff.workDay)})`);
}

/** The trips of other days that are counted on `date` (the shift that started on `date` goes on after midnight). */
function joinedTrips(driver, date) {
  return driver.trips.filter((t) => t.eff.workDay === date && t.eff.departure && isoDate(t.eff.departure) !== date);
}

function tripRow(trip, edit, moveTrip, driver) {
  const removed = trip.edit.removed;
  const counted = trip.eff.countsHours && trip.eff.minutes > 0;
  const regular = trip.eff.regular;
  // The hours of the trip: its driving time plus the time added to the day when this trip opens or closes it.
  const added = (trip.eff.addedBeforeMin ?? 0) + (trip.eff.addedAfterMin ?? 0);
  const hoursTitle = counted
    ? added > 0 ? `${duration(trip.eff.minutes)} în cursă + ${duration(added)} adăugat (vezi orele de plecare și de sosire)` : ""
    : trip.eff.arrival ? "" : "Sosire necunoscută: durata nu se numără";
  // What does not fit the columns goes on a line of its own under the row (only when there is something to say).
  const notes = [
    trip.generated && trip.movedDays ? h("small", { class: "moved-note" }, `mutată ${movedText(trip.movedDays)}`) : null,
    sameShiftNote(trip),
    trip.generated && trip.kind === "transfer" && !removed ? moveControls(trip, moveTrip) : null,
  ].filter(Boolean);
  const hint = trip.kind === "tachograph" ? `${TACHOGRAPH_HINT} (${trip.label})` : GENERATED_HINT;
  const cells = [
    h("div", { class: "c-kind" },
      h("span", { class: `badge ${trip.kind}`, title: trip.generated ? hint : trip.car ? `Mașina din API: ${carText(trip)}` : "" }, KIND_LABELS[trip.kind] ?? trip.kind),
      trip.manual ? h("span", { class: "muted", title: "Adăugată manual" }, " ✎") : null,
      trip.generated ? h("span", { class: "muted", title: hint }, " auto") : null),
    h("div", { class: "c-time" }, timeCell(driver, trip, "departure", edit)),
    h("div", { class: "c-time" }, timeCell(driver, trip, "arrival", edit)),
    h("div", { class: "c-place" }, placeInput(trip, "from", edit)),
    h("div", { class: "c-place" }, placeInput(trip, "to", edit)),
    h("div", { class: `c-num calc ${counted ? "strong" : ""}`, title: hoursTitle }, counted ? duration(trip.eff.minutes + added) : "–"),
    h("div", { class: "c-num money" }, trip.eff.excursion ? h("small", { class: "muted", title: trip.eff.priceNote }, "tahograf") : regular ? lei(trip.eff.price) : priceInput(trip, edit)),
    h("div", { class: "c-act" },
      removed
        ? h("button", { class: "icon-btn", title: "Pune cursa la loc", onclick: () => edit((d) => (d.trips.find((x) => x.id === trip.id).edit.removed = false)) }, "↺")
        : h("button", { class: "icon-btn", title: trip.manual ? "Șterge cursa adăugată" : trip.kind === "tachograph" ? "Ascunde rândul (drumul rămâne pe tahograf)" : trip.generated ? "Scoate deplasarea (nu se mai generează la locul ăsta)" : "Scoate cursa din pontaj", onclick: () => edit((d) => {
            if (trip.manual) d.trips.splice(d.trips.findIndex((x) => x.id === trip.id), 1);
            else d.trips.find((x) => x.id === trip.id).edit.removed = true;
          }) }, "✕")),
    notes.length ? h("div", { class: "trip-notes" }, notes) : null,
  ];
  const edited = trip.edit.departure != null || trip.edit.arrival != null || trip.edit.from != null || trip.edit.to != null;
  return h("div", { class: `row trip-row ${removed ? "removed" : ""} ${trip.eff.excursion ? "excursion" : ""} ${trip.generated ? "generated" : ""} ${edited ? "edited" : ""}`, "data-row": `trip:${trip.id}` }, cells);
}

/** A caption above a control, so nobody has to guess what an empty box is for. */
const labelled = (text, control, title) => h("label", { class: "ctl", title }, h("span", {}, text), control);

const pauseId = (pause) => `${pause.prev}>${pause.next}`;

/**
 * What the office decides about the time between two trips: staționare or pauză, nothing else. The box with the hours
 * appears only for a staționare (a pauză counts nothing). The choice equal to what the rules say is stored as "auto",
 * so a later change of the rules still reaches it.
 */
function pauseControls(driver, pause, edit) {
  const decide = (patch) => edit((d) => setPause(d, pause, patch));
  const state = pause.state;
  const station = isStation(pause);
  if (pause.kind === "overlap") return h("div", { class: "pause-ctl" }, h("p", { class: "pause-hint" }, pauseHint(pause)));
  const select = h("select", { class: `pause-state ${state !== "auto" ? "manual" : ""}`, "data-key": `state:${pause.prev}`,
    onchange: (e) => {
      const wantStation = e.target.value === "station";
      decide({ state: wantStation === (pause.kind === "normal") ? "auto" : wantStation ? "stayed" : "off" });
    } },
    PAUSE_CHOICES.map(([value, label]) => h("option", { value, selected: (value === "station") === station }, label)));

  const hours = bound({
    className: "pause-hours",
    dataset: { key: `hours:${pause.prev}` },
    placeholder: "ex. 4:30",
    get: () => pause,
    format: (p) => (p.hoursOverride != null ? hoursText(p.hoursOverride) : ""),
    parse: (text) => parseHours(text, 999),
    classes: (p) => (p.hoursOverride != null ? "manual" : ""),
    title: "Ore de staționare scrise de tine (ex. 4, 4:30, 30). Gol = se numără după alegerea de mai sus.",
    commit: (value) => decide({ hours: value }),
  });
  const note = bound({
    className: "pause-note",
    dataset: { key: `note:${pause.prev}` },
    placeholder: "ce scrie pe foaia șoferului",
    get: () => pause,
    format: (p) => p.note,
    parse: (text) => text.trim(),
    commit: (value) => decide({ note: value }),
  });

  const id = pauseId(pause);
  const open = opened.has(id);
  const decided = state !== "auto";
  const fields = [labelled("Ce este?", select)];
  // Hours and note are always there once the controls are open; before that a button opens them.
  // A pauză counts nothing, so hours typed for it would mean nothing.
  if (station && (decided || open || pause.hoursOverride != null)) fields.push(labelled("Ore de staționare", hours));
  if (decided || open || pause.note) fields.push(labelled("Notă", note));
  if (!decided && !open && pause.hoursOverride == null && !pause.note) {
    fields.push(h("button", { class: "btn small ghost", title: station ? "Scrie orele singur sau adaugă o notă" : "Adaugă o notă", onclick: () => { opened.add(id); edit(() => {}); } }, station ? "✎ Ore sau notă" : "✎ Notă"));
  }
  return h("div", { class: "pause-ctl" }, h("div", { class: "pause-fields" }, fields), h("p", { class: "pause-hint" }, pauseHint(pause)));
}

/** Where the driver is while he waits: "la Constanta" or "Otopeni → Constanta" when he comes back some other way. */
const pausePlace = (pause) => (pause.placeFrom === pause.placeTo ? `la ${pause.placeFrom}` : `${pause.placeFrom} → ${pause.placeTo}`);

/** A pause that needs a look or was already decided shows its controls; a routine wait shows a single line. */
function needsControls(pause) {
  const decided = pause.state !== "auto" || pause.hoursOverride != null || !!pause.note;
  return decided || pause.kind === "overlap" || pause.alerts.some((a) => a.level !== "info") || opened.has(pauseId(pause));
}

/** The wait between two trips: one line (what, from when to when, how much counts), and under it the controls and remarks if it needs them. */
function pauseBlock(driver, pause, edit, resolveOverlap) {
  const quiet = pause.kind === "rest" && pause.state === "auto" && !pause.alerts.length;
  const cls = pauseClass(pause);
  const counted = pause.countedMin > 0;
  const overlap = pause.kind === "overlap";
  const controls = needsControls(pause);
  const change = h("button", { class: "btn small ghost", title: "Alege ce a fost, scrie orele sau o notă", onclick: () => { opened.add(pauseId(pause)); edit(() => {}); } }, "Schimbă");
  const line = h("div", { class: "row pause-line" },
    h("div", { class: "c-kind" }, h("span", { class: `badge pause ${cls}` }, PAUSE_BADGES[cls])),
    h("div", { class: "pause-what" },
      h("b", {}, `${formatWhen(pause.start, pause.start)} → ${formatWhen(pause.end, pause.start)}`),
      h("span", { class: "pause-span" }, overlap ? `se suprapun cu ${spanText(-pause.gapMin)}` : `pauză de ${spanText(pause.gapMin)}`),
      h("span", { class: "muted" }, pausePlace(pause)),
      overlap
        ? h("button", { class: "btn small primary", title: "Ora de plecare a fiecărei curse e reală, sosirea e doar estimată. Mută sosirea cursei dinainte (iar dacă ar rămâne prea scurtă, și plecarea celei de după) ca să nu se mai suprapună. Se schimbă doar aceste două curse.", onclick: () => resolveOverlap(pause) }, "Rezolvă suprapunerea")
        : null),
    h("div", { class: `c-num calc ${counted ? "strong" : ""}`, title: counted ? "Cât se numără din pauză, în ore" : "Nu se numără în ore" }, counted ? duration(pause.countedMin) : "–"),
    h("div", { class: "c-num money calc" }, pause.extraPay > 0 ? lei(pause.extraPay) : ""),
    h("div", { class: "c-act" }, controls ? null : change));
  return h("div", { class: `pause ${cls} ${quiet ? "quiet" : ""}`, "data-row": `pause:${pause.prev}` },
    line,
    controls ? h("div", { class: "pause-detail" }, pauseControls(driver, pause, edit)) : null,
    pause.alerts.length ? h("div", { class: "pause-detail" }, alertList(pause.alerts)) : null);
}

/** One figure of the day header, the caption before the value ("Ore zi 8:00"). */
const dayStat = (label, value, tone = "", title) => h("span", { class: `day-stat ${tone}`, title }, h("small", {}, label), h("b", {}, value));

/** The clock minutes of an ISO date-time ("2026-10-05T12:00:00" → 720). */
const isoMinutes = (iso) => Number(iso.slice(11, 13)) * 60 + Number(iso.slice(14, 16));

/**
 * What the time added to a day is called next to each time, in words only (the numbers and the rules are the same on both
 * sides). At the departure it makes the time earlier (12:00 → 11:30), so it is taken *from* the time: "scăzut", with a "−".
 * At the arrival it makes the time later (12:00 → 12:30), so it is "adăugat", with a "＋".
 */
const FILL_WORDS = {
  departure: {
    label: "scăzut",
    glyph: "−",
    start: "Scade timp din ora de plecare (jumătate de oră; apoi îl schimbi)",
    done: (minutes, was, now) => `S-a scăzut ${duration(minutes)} din ora de plecare: inițial era ${was}, acum e ${now}.`,
    none: "Nu s-a scăzut timp din ora de plecare (scris de birou).",
    box: "Timp scăzut din ora de plecare (ora se face mai devreme). Scrie orele (ex. 1, 0:30), 0 = nimic, gol = după reguli.",
  },
  arrival: {
    label: "adăugat",
    glyph: "＋",
    start: "Adaugă timp la ora de sosire (jumătate de oră; apoi îl schimbi)",
    done: (minutes, was, now) => `S-a adăugat ${duration(minutes)} la ora de sosire: inițial era ${was}, acum e ${now}.`,
    none: "Nu s-a adăugat timp la ora de sosire (scris de birou).",
    box: "Timp adăugat la ora de sosire (ora se face mai târziu). Scrie orele (ex. 1, 0:30), 0 = nimic, gol = după reguli.",
  },
};

/**
 * The departure or the arrival of a trip. The first departure and the last arrival of a day carry the time added to the day:
 * the cell then shows the time that counts (what the Excel writes: the departure earlier, the arrival later), and under it
 * what it was before ("era 12:00", the real time, still editable here) and how much was taken from the departure / added to
 * the arrival (a box: type to change it, 0 = nothing, empty = back to the rules; see [`FILL_WORDS`]). Any other time is the
 * plain box. Where nothing was added a small − / ＋ adds some by hand.
 */
function timeCell(driver, trip, side, edit) {
  const departure = side === "departure";
  const edge = departure ? trip.eff.opensDay : trip.eff.closesDay;
  const plain = timeInput(trip, side, edit);
  if (!edge || trip.edit.removed) return plain;
  const key = departure ? "before" : "after";
  const date = trip.eff.workDay;
  const added = (departure ? trip.eff.addedBeforeMin : trip.eff.addedAfterMin) ?? 0;
  const typed = driver.fills?.[date]?.[key];
  const words = FILL_WORDS[side];
  if (added <= 0 && typed == null) {
    return h("div", { class: "timed" }, plain,
      h("button", { class: "icon-btn add-time", type: "button", title: words.start, onclick: () => edit((d) => setFill(d, date, key, 30)) }, words.glyph));
  }
  const real = isoMinutes(trip.eff[side]);
  const counted = hhmm(departure ? real - added : real + added);
  const sentence = added > 0 ? words.done(added, hhmm(real), counted) : words.none;
  const box = bound({
    className: "fill-input",
    dataset: { key: `fill-${key}:${date}` },
    placeholder: "0",
    get: () => trip,
    format: (t) => duration(departure ? t.eff.addedBeforeMin : t.eff.addedAfterMin),
    parse: (text) => {
      const hours = parseHours(text, 12);
      return hours === undefined ? undefined : hours === null ? null : Math.round(hours * 60);
    },
    classes: () => (driver.fills?.[date]?.[key] != null ? "manual" : ""),
    title: () => words.box,
    commit: (value) => edit((d) => setFill(d, date, key, value)),
  });
  return h("div", { class: "timed has-added", title: sentence },
    h("b", { class: "counted" }, counted),
    h("div", { class: "was" }, h("small", {}, "era"), plain, h("small", {}, words.label), box));
}

/** Types the time added to a day on one side (`"before"` / `"after"`, in minutes; `null` = back to the rules). */
export function setFill(driver, date, side, minutes) {
  driver.fills ??= {};
  const edit = (driver.fills[date] ??= { before: null, after: null });
  edit[side] = minutes;
  if (edit.before == null && edit.after == null) delete driver.fills[date];
}

/** Gives a day fixed by hand (see "Reglează după Excel") back to the rules. */
export function clearSetHours(driver, date) {
  if (driver.setHours) delete driver.setHours[date];
}

/** The button of a day whose hours were fixed by hand: the day goes back to what its trips and the rules make of it. */
const undoAdjustButton = (date, edit) =>
  h("button", { class: "btn small ghost", title: "Ziua revine la orele ei din curse și din timpul adăugat (după reguli).", onclick: () => edit((d) => clearSetHours(d, date)) }, "Anulează reglarea");

/** The day header's figure for an adjusted day: how much the fixed hours add to (or take from) what the trips and the rules make. */
const adjustStat = (row) => dayStat("Reglare după Excel", signed(row.adjustMin), "adjust");

/** The calendar entry (weekend, holiday) of an ISO date of the month; undefined outside the month. */
const dayInfo = (sheet, date) => sheet.days.find((d) => `${sheet.year}-${String(sheet.month).padStart(2, "0")}-${String(d.day).padStart(2, "0")}` === date);

/**
 * Days without any trip, one run of consecutive calendar days per block. Each day can be marked as leave with its kind
 * (CO, CM, CP, CFP); the select above the days sets the same kind on all of them at once. Only these days can be leave:
 * a day with even one trip is a working day.
 */
function leaveRunRows(driver, sheet, run, edit) {
  const leaves = driver.leaves ?? {};
  const set = (dates, code) => edit((d) => setLeave(d, dates, code));
  const marked = run.filter((date) => leaves[date]).length;
  const first = run[0];
  const last = run.at(-1);
  const title = run.length === 1 ? `Zi liberă · ${weekdayName(first)} ${shortDate(first)}` : `${run.length} zile libere · ${shortDate(first)} – ${shortDate(last)}`;
  const kinds = (chosen) => LEAVE_TYPES.map(([code, name]) => h("option", { value: code, selected: code === chosen }, `${name} (${code})`));
  // The quick choice covers the working days (Mon–Fri, no holiday) of the block; a weekend or a holiday is chosen day by day.
  const working = run.filter((date) => { const info = dayInfo(sheet, date); return info && !info.weekend && !info.holiday; });
  const all = working.length > 1
    ? h("label", { class: "ctl inline", title: "Alege același concediu pentru zilele lucrătoare libere de aici (luni–vineri, fără sărbători). Sâmbăta, duminica și sărbătorile le alegi tu, una câte una." },
        h("span", {}, "Toate zilele lucrătoare"),
        h("select", { class: "leave-select", "data-key": `leaverun:${first}`, onchange: (e) => { if (e.target.value) set(e.target.value === "none" ? run : working, e.target.value === "none" ? null : e.target.value); } },
          h("option", { value: "" }, "alege…"), h("option", { value: "none" }, "Fără concediu (toate zilele)"), ...kinds(null)))
    : null;
  const days = run.map((date) => {
    const info = dayInfo(sheet, date);
    const code = leaves[date] ?? "";
    const excluded = driver.excludedDays.includes(date);
    // A day with no trip that has hours anyway: the office fixed them (from an Excel file).
    const fixed = !code && !excluded ? driver.setHours?.[date] : 0;
    return h("div", { class: `leave-day ${info?.weekend ? "off" : ""} ${info?.holiday ? "holiday" : ""} ${code ? "on" : ""} ${excluded ? "excluded" : ""}`,
      title: excluded ? "Ziua e scoasă din pontaj, deci concediul nu se numără" : info?.holiday ?? "" },
      h("b", {}, `${weekdayName(date).slice(0, 3)} ${shortDate(date)}`),
      h("select", { class: `leave-select ${code ? "manual" : ""}`, "data-key": `leave:${date}`, title: "Felul concediului. „Fără” = zi liberă obișnuită.", onchange: (e) => set([date], e.target.value || null) },
        h("option", { value: "", selected: !code }, "Fără concediu"),
        ...kinds(code)),
      fixed > 0 ? h("span", { class: "pill adjusted", title: "Ziua nu are curse, dar are ore: au fost aduse la ce scria în Excel" }, `ore fixate după Excel: ${duration(fixed)}`) : null,
      fixed > 0 ? undoAdjustButton(date, edit) : null,
      excluded ? h("button", { class: "btn small ghost", title: "Pune ziua la loc în pontaj", onclick: () => edit((d) => toggleDay(d, date)) }, "Pune ziua la loc") : null);
  });
  return h("section", { class: "day leave-run", "data-row": `leave:${first}` },
    h("header", { class: "day-head" },
      h("div", { class: "day-title" }, h("b", {}, title), h("span", { class: "muted" }, "fără nicio cursă")),
      marked ? h("span", { class: "pill code" }, `${marked} ${marked === 1 ? "zi" : "zile"} de concediu`) : null,
      all),
    h("div", { class: "leave-days" }, days));
}

function daySection(driver, sheet, date, trips, edit, { resolveOverlap, moveTrip }) {
  const row = driver.days.find((d) => d.date === date);
  const info = dayInfo(sheet, date);
  const outside = !info;
  const excursionOnly = trips.length > 0 && trips.every((t) => t.eff.excursion);
  const excluded = !!row?.excluded;
  const joined = joinedTrips(driver, date);
  const cars = [...new Set(trips.map(carText).filter(Boolean))];
  // Every trip listed here is counted on the day of an earlier shift: this day has no hours of its own to show.
  const elsewhere = trips.length > 0 && trips.every((t) => t.eff.workDay && t.eff.workDay !== date);
  // The hours of this day were fixed by hand (from an Excel file): it says so, and how to give it back to the rules.
  const adjusted = !!row?.adjusted && !excluded;
  const head = h("header", { class: "day-head" },
    h("div", { class: "day-title" },
      h("b", {}, weekdayName(date)),
      h("span", { class: "day-date" }, shortDate(date)),
      info?.holiday ? h("span", { class: "pill holiday" }, info.holiday) : null,
      outside ? h("span", { class: "pill" }, "în afara lunii: nu se numără") : null,
      joined.length
        ? h("span", { class: "pill", title: "Cursa de întoarcere pleacă după ceas în ziua următoare, dar se trece pe ziua cursei de plecare: orele, noaptea și intervalele ei sunt pe această zi." },
            `(include ${joined.length === 1 ? "cursa" : "cursele"} de pe ziua următoare, ${[...new Set(joined.map((t) => shortDate(isoDate(t.eff.departure))))].join(", ")})`)
        : null,
      elsewhere ? h("span", { class: "pill" }, `(orele se numără pe ziua dinainte, ${[...new Set(trips.map((t) => shortDate(t.eff.workDay)))].join(", ")})`) : null,
      excursionOnly ? h("span", { class: "pill excursion" }, trips.every((t) => t.kind === "tachograph") ? "drum pe tahograf · se pontează din tahograf" : "excursie · se pontează din tahograf") : null,
      excluded ? h("span", { class: "pill" }, "scoasă din pontaj") : null,
      adjusted ? h("span", { class: "pill adjusted", title: "Orele zilei au fost aduse la ce scria în Excel" }, "ore fixate după Excel") : null,
      cars.length ? h("small", { class: "muted", title: "Mașina, modelul și locurile din API (model sau locuri mari = vehicul de categoria D)" }, cars.join(" / ")) : null),
    row && !elsewhere
      ? h("div", { class: "day-stats" },
          dayStat("Curse", row.legs, "", "Curse regulate în ziua asta"),
          dayStat("Ore zi", duration(row.totalMin), "total", "Cât a fost în cursă, cu timpul adăugat la prima plecare și la ultima sosire (se vede în orele cursei, mai jos). Staționarea nu intră aici."),
          adjusted ? adjustStat(row) : null,
          dayStat("Staționare", duration(row.stationMin), "muted", STATION_NOT_COUNTED),
          dayStat("Estimare", `~${lei(row.payTotal)} lei`, "muted", "Plată orientativă pentru ziua asta"))
      : null,
    adjusted ? undoAdjustButton(date, edit) : null,
    row && !elsewhere ? h("button", { class: "btn small ghost", onclick: () => edit((d) => toggleDay(d, date)) }, excluded ? "Pune ziua la loc" : "Scoate ziua din pontaj") : null);
  const body = [];
  const pauseOf = new Map(driver.pauses.map((p) => [p.prev, p]));
  for (const trip of trips) {
    body.push(tripRow(trip, edit, moveTrip, driver));
    const pause = pauseOf.get(trip.id);
    // Two trips that meet with no time between them (a generated drive and the trip it leads to) have nothing to show.
    const meets = pause && pause.gapMin === 0 && !needsControls(pause) && !pause.alerts.length;
    if (pause && !meets) body.push(pauseBlock(driver, pause, edit, resolveOverlap));
  }
  return h("section", { class: `day ${info?.weekend ? "off" : ""} ${info?.holiday ? "holiday" : ""} ${excluded ? "excluded" : ""}`, "data-row": `day:${date}` },
    head,
    row?.alerts.length ? h("div", { class: "day-alerts" }, alertList(row.alerts)) : null,
    h("div", { class: "day-rows" }, body));
}

// ---------------------------------------------------------------------------------------------------------------------
// Adding a trip
// ---------------------------------------------------------------------------------------------------------------------

/** Asks for a trip the API does not have (typically the passenger leg back). Resolves with the trip, or null. */
export async function askNewTrip(driver, sheet) {
  const last = driver.trips.filter((t) => !t.edit.removed).at(-1);
  const month = `${sheet.year}-${String(sheet.month).padStart(2, "0")}`;
  const field = (label, control, hint) => h("label", { class: "field" }, h("span", {}, label), control, hint ? h("small", {}, hint) : null);
  const date = h("input", { type: "date", value: last ? isoDate(last.eff.departure) : `${month}-01` });
  const kind = h("select", {}, [["passenger", "Pasager (drumul înapoi, cursă regulată)"], ["eco", "Eco"], ["private", "Privată"], ["vip", "VIP"], ["bus", "Autocar"]].map(([value, label]) => h("option", { value }, label)));
  const from = h("input", { list: "catb-places", value: last?.eff.to ?? "" });
  const to = h("input", { list: "catb-places", value: last?.eff.from ?? "" });
  const departure = h("input", { placeholder: "ex. 11:00", maxlength: 5 });
  const arrival = h("input", { placeholder: "ex. 14:00 (gol = necunoscută)", maxlength: 5 });
  const price = h("input", { placeholder: "doar pentru cursele care nu sunt regulate" });
  const error = h("p", { class: "form-error", hidden: true });
  const body = h("div", { class: "form" }, field("Data", date), field("Tip", kind), field("Din", from), field("Spre", to), field("Plecare", departure), field("Sosire", arrival, "Dacă o completezi, durata drumului intră în ore."), field("Preț (lei)", price), error);
  return showDialog({
    title: `Cursă nouă pentru ${driver.name}`,
    body,
    buttons: [
      { label: "Renunță", value: null },
      {
        label: "Adaugă cursa",
        kind: "primary",
        action: () => {
          const out = (message) => {
            error.textContent = message;
            error.hidden = false;
            return undefined;
          };
          const dep = parseHm(departure.value);
          const arr = parseHm(arrival.value);
          const cost = price.value.trim() === "" ? null : Number(price.value.trim().replace(",", "."));
          if (!date.value) return out("Alege data.");
          if (dep === null || Number.isNaN(dep)) return out("Scrie ora plecării, de exemplu 11:00.");
          if (Number.isNaN(arr)) return out("Ora sosirii nu este validă.");
          if (!from.value.trim() || !to.value.trim()) return out("Completează locul de plecare și cel de sosire.");
          if (cost !== null && !(Number.isFinite(cost) && cost >= 0)) return out("Prețul nu este valid.");
          const start = isoAt(date.value, dep);
          let end = arr === null ? null : isoAt(date.value, arr);
          if (end && end <= start) end = isoAt(date.value, arr + 1440);
          return {
            id: `manual-${Date.now().toString(36)}`,
            kind: kind.value,
            label: "adăugată manual",
            from: from.value.trim(),
            to: to.value.trim(),
            departure: start,
            arrival: end,
            returnAt: null,
            car: "",
            passengers: 0,
            manual: true,
            edit: { departure: null, arrival: null, from: null, to: null, price: cost, removed: false },
          };
        },
      },
    ],
  });
}

// ---------------------------------------------------------------------------------------------------------------------
// The view
// ---------------------------------------------------------------------------------------------------------------------

/**
 * Draws a driver into `container`.
 * `ctx`: { driver(), sheet(), edit(mutate(driver)) → Promise, resolveOverlap(pause) → Promise,
 * moveTrip(trip, days) → Promise (a drive made by the app, moved by whole days), addTrip() → Promise }.
 */
export function renderCatbDriver(container, ctx) {
  const driver = ctx.driver();
  const sheet = ctx.sheet();
  const edit = ctx.edit;
  const t = driver.totals;
  const excursions = driver.trips.filter((trip) => trip.eff.excursion && trip.kind !== "tachograph" && !trip.edit.removed).length;

  const proposals = driver.proposals.length
    ? h("div", { class: "proposals" },
        h("div", { class: "proposals-head" },
          h("b", {}, "Cum se poate încadra în plafon"),
          h("button", { class: "btn small", onclick: () => edit((d) => d.proposals.forEach((p) => applyProposal(d, p))) }, "Aplică toate"),
          h("small", { class: "muted" }, "Doar sugestii: tu hotărăști ce se scoate.")),
        h("ul", {}, driver.proposals.map((p) =>
          h("li", {}, h("span", {}, p.text, p.pay >= 0.5 ? h("small", { class: "muted" }, ` (~${lei(p.pay)} lei din estimare)`) : null), h("button", { class: "btn small", onclick: () => edit((d) => applyProposal(d, p)) }, "Aplică")))))
    : null;

  // The weeks live in the checks panel; their remarks (week_hours / week_rest) say the same as the weeks, so they are not listed twice.
  const weekRemark = (a) => a.code === "week_hours" || a.code === "week_rest";
  // The remark about a trip on a day of leave is the card above (it has the answers), so it is not listed again.
  const listed = driver.alerts.filter((a) => a.code !== "leave_trip");
  const alerts = (driver.weeks?.length ? listed.filter((a) => !weekRemark(a)) : listed);
  const weekFlags = flaggedWeeks(driver);
  const weeks = weeksBody(driver, { info: (date) => dayInfo(sheet, date), onToggle: (date) => edit((d) => toggleDay(d, date)) });
  const red = alerts.some((a) => a.level === "alert");
  const todo = alerts.length + weekFlags + driver.proposals.length;
  const count = (n, one, many) => `${n} ${n === 1 ? one : many}`;
  const review = alerts.length || weeks || proposals
    ? h("details", { class: `review ${todo ? (red ? "red" : "warn") : ""}`, open: reviewOpen.get(driver.id) ?? false, ontoggle: (e) => reviewOpen.set(driver.id, e.target.open) },
        h("summary", {},
          h("b", {}, todo ? "De verificat" : "Verificări"),
          todo
            ? h("span", { class: "review-counts" },
                alerts.length ? h("span", {}, count(alerts.length, "avertisment", "avertismente")) : null,
                weekFlags ? h("span", { title: "Săptămâni peste limita de ore în cursă sau fără zilele libere cerute" }, count(weekFlags, "săptămână cu probleme", "săptămâni cu probleme")) : null,
                driver.proposals.length ? h("span", {}, count(driver.proposals.length, "sugestie", "sugestii")) : null)
            : h("span", { class: "muted" }, "totul în regulă")),
        h("div", { class: "review-body" }, alerts.length ? alertList(alerts) : null, weeks, proposals))
    : null;

  const addTrip = async () => {
    const trip = await ctx.addTrip();
    if (trip) edit((d) => d.trips.push(trip));
  };
  // Name, the figures that matter and the column captions stay on screen while the days scroll under them.
  const sticky = h("div", { class: "driver-sticky" },
    h("div", { class: "driver-bar" },
      h("h3", {}, driver.name),
      h("div", { class: "bar-figures" },
        chip("Total ore", duration(t.totalMin), {
          tone: t.overMin > 0 ? "bad" : "",
          title: "Orele din curse, cu timpul adăugat în orele de plecare și de sosire ale zilei (o oră pe cursă regulată, fără ca o zi să treacă de 8 ore: Reguli → Categoria B). Staționarea nu intră aici.",
        }),
        driver.newHire ? chip("Angajat nou", driver.started ? `din ${longDate(driver.started)}` : "", { tone: "new", title: NEW_HIRE_TITLE }) : null,
        driver.capMin == null
          ? null
          : driver.newHire && driver.capMin !== sheet.capMin
            ? chip("Normă de la angajare", duration(driver.capMin), { title: `${NEW_HIRE_TITLE} Plafonul general: ${duration(sheet.capMin)}. Orele pe lună setate în ⚙ Opțiuni au întâietate.` })
            : driver.capMin !== sheet.capMin
              ? chip("Plafon propriu", duration(driver.capMin), { title: `Orele pe lună setate pentru ${driver.name} (⚙ Opțiuni). Plafonul general: ${duration(sheet.capMin)}.` })
              : chip("Plafon", duration(sheet.capMin), { title: `${sheet.weekdays} zile luni–vineri × 8 ore (sărbătorile incluse)` }),
        t.overMin > 0 ? chip("Depășire", duration(t.overMin), { tone: "bad" }) : null,
        chip("Estimare plată", `~${lei(t.payTotal)} lei`, { title: `Curse ${lei(t.payLegs)} · exterioare ${lei(t.payExterior)} · staționare ${lei(t.payStation)}. Orientativ.` })),
      h("button", { class: "btn small", onclick: addTrip }, "＋ Adaugă cursă"),
      ctx.options ? h("button", { class: "btn small", title: "Orele pe săptămână și pe lună pe care le poate lucra", onclick: ctx.options }, "⚙ Opțiuni") : null),
    h("div", { class: "row col-head" }, COLUMNS.map(([text, cls]) => h("div", { class: cls }, text))));

  const facts = h("div", { class: "chips driver-facts" },
    chip("Zile", t.days),
    chip("Curse regulate", t.legs),
    chip("Staționare (nu intră în total)", duration(t.stationMin), { title: `Dedusă: plecarea cursei următoare minus sosirea celei dinainte. ${STATION_NOT_COUNTED}` }),
    excursions ? chip("Curse de excursie (tahograf)", excursions, { title: "Cursele în afara județului fără tarif sunt excursii: ies din Categoria B, se pontează din tahograf, nu intră în ore și nu se plătesc aici." }) : null,
    Object.keys(t.leaveDays ?? {}).length
      ? chip("Concediu", LEAVE_TYPES.filter(([code]) => t.leaveDays[code]).map(([code]) => `${code} ${t.leaveDays[code]}`).join(" · "), { title: "Zilele fără nicio cursă pe care le-ai marcat ca fiind concediu" })
      : null);

  // A trip sits under the day it leaves (the Excel may count it on another day: see `sameShiftNote`).
  const byDate = new Map();
  for (const trip of driver.trips) {
    const date = isoDate(trip.eff.departure ?? trip.departure);
    if (!byDate.has(date)) byDate.set(date, []);
    byDate.get(date).push(trip);
  }
  // Days with trips and blocks of free days, together, in date order.
  const blocks = [...byDate.keys()].map((date) => ({ date, draw: () => daySection(driver, sheet, date, byDate.get(date), edit, ctx) }));
  for (const run of freeRuns(driver.freeDays ?? [])) blocks.push({ date: run[0], draw: () => leaveRunRows(driver, sheet, run, edit) });
  blocks.sort((a, b) => (a.date < b.date ? -1 : a.date > b.date ? 1 : 0));

  // A trip arrived on a day of leave: the office says whether he worked (it is not hidden among the other remarks).
  const onLeave = driver.leaveConflicts?.length
    ? h("section", { class: "leave-warning" },
        h("h4", {}, "⚠ Vezi că am primit cursă la persoana asta care avea concediu."),
        h("p", { class: "muted" }, "Alege pentru fiecare zi dacă a lucrat sau nu. Până atunci concediul zilei nu se numără."),
        leaveConflictRows(driver, (conflict, worked) => edit((d) => resolveLeaveConflict(d, conflict, worked))))
    : null;

  container.replaceChildren(
    sticky,
    h("div", { class: "driver-body" },
      onLeave,
      facts,
      review,
      blocks.length ? h("div", { class: "days" }, blocks.map((block) => block.draw())) : h("div", { class: "empty-note" }, "Șoferul nu are curse în luna aceasta.")));
}

/**
 * The days of leave on which a trip arrived, each with its trips and the two answers: he worked that day, or he did not.
 * `choose(conflict, worked)` does the rest (see [`resolveLeaveConflict`]).
 */
export function leaveConflictRows(driver, choose) {
  const tripLine = (id) => {
    const trip = driver.trips.find((t) => t.id === id);
    if (!trip) return null;
    const { departure, arrival, from, to } = trip.eff;
    return h("li", {}, `${isoClock(departure)}${arrival ? `–${isoClock(arrival)}` : ""} · ${from} → ${to}`, trip.generated ? h("small", { class: "muted" }, " (adăugată de aplicație)") : null);
  };
  return h("div", { class: "leave-conflicts" }, (driver.leaveConflicts ?? []).map((conflict) =>
    h("div", { class: "leave-conflict", "data-row": `leave-conflict:${conflict.date}` },
      h("div", { class: "leave-conflict-head" },
        h("b", {}, `${weekdayName(conflict.date)} ${shortDate(conflict.date)}`),
        h("span", { class: "pill code" }, `${leaveName(conflict.code)} (${conflict.code})`)),
      h("ul", {}, conflict.trips.map(tripLine)),
      h("div", { class: "leave-choice" },
        h("button", { class: "btn small", type: "button", title: "Concediul acestei zile se scoate și cursele se numără în pontaj.", onclick: () => choose(conflict, true) }, "A lucrat în ziua aceea"),
        h("button", { class: "btn small", type: "button", title: "Cursele acestei zile ies din pontaj (le poți pune la loc cu ↺) și concediul rămâne.", onclick: () => choose(conflict, false) }, "N-a lucrat (rămâne concediu)")))));
}

/** Column captions of the trip rows, with the class of the cell they sit over (the rows use the same grid). */
const COLUMNS = [["Tip", "c-kind"], ["Plecare", "c-time"], ["Sosire", "c-time"], ["Din", "c-place"], ["Spre", "c-place"], ["Ore", "c-num"], ["Lei", "c-num"], ["", "c-act"]];

/** Whether the checks panel of a driver (driver id → open) is open, so a redraw after an edit does not close it. */
const reviewOpen = new Map();
