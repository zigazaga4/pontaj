// The one month the whole app works on: the tachograph, Categoria B, Birou, Garaj and Oraș all show it, and the Excel file is
// made for it. It is chosen in the bar at the top and remembered between starts of the app.
import { monthFields } from "./month_bar.js";

const KEY = "pontaj.month";

/** The month remembered from the last time, else the month before this one (the pontaj is made for a month that has ended). */
function initial(today) {
  try {
    const saved = JSON.parse(localStorage.getItem(KEY) ?? "null");
    if (Number.isInteger(saved?.year) && saved.month >= 1 && saved.month <= 12) return { year: saved.year, month: saved.month };
  } catch {
    // an unreadable value: the default below
  }
  const previous = new Date(today.getFullYear(), today.getMonth() - 1, 1);
  return { year: previous.getFullYear(), month: previous.getMonth() + 1 };
}

/**
 * Returns { get(), set(year, month), onChange(fn), fields() }: `set` tells every listener when the month really changes (and
 * resolves when all of them are done); `fields()` are the month and year pickers for the bar.
 */
export function createPeriod(today = new Date()) {
  let current = initial(today);
  const listeners = [];
  const get = () => ({ ...current });
  async function set(year, month) {
    if (year === current.year && month === current.month) return;
    current = { year, month };
    localStorage.setItem(KEY, JSON.stringify(current));
    // The tabs open the month each on its own, at the same time.
    await Promise.all(listeners.map((listener) => listener(get())));
  }
  const onChange = (fn) => listeners.push(fn);
  // Only the two pickers: the bar at the top has little room (its label says what they are).
  const fields = () => monthFields(current, set, today).map((label) => label.querySelector("select"));
  return { get, set, onChange, fields };
}
