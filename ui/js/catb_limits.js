// Opțiuni șofer (Categoria B): how many hours one driver may work in a week and in a month, instead of the general rules
// (Reguli → Categoria B for the week, 8 h × the Mon–Fri days for the month). The list lives in the settings
// (`catb.driverLimits`, one entry per driver id), so every month obeys it; Rust checks the weeks and the month against it.
import { h, field } from "./dom.js";
import { showDialog } from "./dialog.js";
import { hoursText as hoursOf } from "./time.js";

/** "40", "37,5", "37.5" or "37:30" hours → minutes; "" → null (the general rule); anything else → NaN. */
export function parseLimitHours(text) {
  const value = String(text ?? "").trim();
  if (value === "") return null;
  const clock = value.match(/^(\d{1,3}):(\d{2})$/);
  if (clock) return Number(clock[2]) < 60 ? Number(clock[1]) * 60 + Number(clock[2]) : NaN;
  if (!/^\d{1,3}([.,]\d{1,2})?$/.test(value)) return NaN;
  return Math.round(Number(value.replace(",", ".")) * 60);
}

/** Minutes → what the field shows: "40", "37:30". */
const hoursText = (min) => hoursOf(min / 60);

/** The limits set for this driver, or null. */
export const limitOf = (limits, id) => limits.find((limit) => limit.id === id) ?? null;

/** Has the entry anything set? (An entry with both limits empty is the general rule and leaves the list.) */
export const hasOwn = (limit) => limit != null && (limit.weekMaxMin != null || limit.monthMaxMin != null);

/** "30 h/săpt. · 120 h/lună" for the list of drivers; "" when nothing is his own. */
export function limitText(limit) {
  if (!hasOwn(limit)) return "";
  const part = (min, per) => (min == null ? null : min > 0 ? `${hoursText(min)} h/${per}` : `fără limită/${per}`);
  return [part(limit.weekMaxMin, "săpt."), part(limit.monthMaxMin, "lună")].filter(Boolean).join(" · ");
}

/**
 * The window of the options of one driver. Resolves with `{ weekMaxMin, monthMaxMin }` (null = the general rule) or null when
 * it is closed without saving.
 * @param {{ id: number, name: string }} driver
 * @param {{ weekMaxMin?: number|null, monthMaxMin?: number|null } | null} limit what is set now
 * @param {{ weekMin: number, monthMin: number, weekdays: number }} general the general rules of the month on screen
 */
export function askDriverLimits(driver, limit, general) {
  const input = (min) => h("input", { type: "text", inputmode: "decimal", size: 8, value: min == null ? "" : hoursText(min) });
  const week = input(limit?.weekMaxMin);
  const month = input(limit?.monthMaxMin);
  const error = h("p", { class: "form-error", role: "alert" });
  week.placeholder = general.weekMin > 0 ? `general: ${hoursText(general.weekMin)}` : "general: fără limită";
  month.placeholder = `general: ${hoursText(general.monthMin)}`;
  const body = h("div", { class: "form" },
    h("p", { class: "muted" }, `Orele pe care ${driver.name} le poate lucra. Gol = regula generală. Se aplică în toate lunile.`),
    field("Ore pe săptămână", week, `Timpul în cursă dintr-o săptămână (7 zile de la 1 ale lunii). Peste el apare avertisment. 0 = fără limită. General: ${general.weekMin > 0 ? `${hoursText(general.weekMin)} ore` : "fără limită"} (Reguli → Categoria B).`),
    field("Ore pe lună", month, `Plafonul lui lunar: orele din pontaj peste el apar ca depășire, cu zile propuse de scos. General luna aceasta: ${hoursText(general.monthMin)} ore (8 ore × ${general.weekdays} zile luni–vineri, fără sărbători).`),
    error);
  const read = () => {
    const values = { weekMaxMin: parseLimitHours(week.value), monthMaxMin: parseLimitHours(month.value) };
    if (Number.isNaN(values.weekMaxMin)) return error.replaceChildren("Orele pe săptămână nu sunt valide (ex. 40, 37,5 sau 37:30)."), undefined;
    if (Number.isNaN(values.monthMaxMin)) return error.replaceChildren("Orele pe lună nu sunt valide (ex. 120, 120,5 sau 120:30)."), undefined;
    if (values.weekMaxMin != null && values.weekMaxMin > 7 * 24 * 60) return error.replaceChildren("O săptămână are cel mult 168 de ore."), undefined;
    if (values.monthMaxMin === 0) return error.replaceChildren("Orele pe lună trebuie să fie mai mari decât 0 (gol = regula generală)."), undefined;
    if (values.monthMaxMin != null && values.monthMaxMin > 31 * 24 * 60) return error.replaceChildren("O lună are cel mult 744 de ore."), undefined;
    return values;
  };
  return showDialog({
    title: `Opțiuni · ${driver.name}`,
    body,
    buttons: [
      { label: "Renunță", value: null },
      { label: "Regula generală", action: () => ({ weekMaxMin: null, monthMaxMin: null }) },
      { label: "Salvează", kind: "primary", action: read },
    ],
  });
}
