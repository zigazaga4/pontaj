// Aceeași persoană: the lists write some people differently (the tachograph card has three names, the garage list two, the API
// sometimes another spelling). Names linked here are one person in every month: one row in the Excel file, as if they were written
// the same. The links live in the settings (`samePeople`); Rust links, unlinks and says which rows could be one person.
import { h } from "./dom.js";
import { api } from "./api.js";
import { showDialog } from "./dialog.js";
import { MONTHS } from "./time.js";

const SOURCES = { tachograph: "Tahograf", tir: "Tir", catB: "Categoria B", office: "Birou", garage: "Garaj", city: "Oraș" };

/** A name with the list it comes from. */
const named = (origin) => h("span", { class: "same-name" }, h("b", {}, origin.name), h("small", {}, SOURCES[origin.group] ?? origin.group));

const section = (title, hint, content) => h("section", { class: "same-section" }, h("h4", {}, title), hint ? h("p", { class: "muted" }, hint) : null, content);

/**
 * The window of the names of one person, for the month of the Excel file.
 * @param {{ year: number, month: number, timesheet: object|null, settings: object, onSettings: (settings: object) => Promise<any> }} options
 *        `timesheet` = the tachograph month on screen (or null); `onSettings` keeps the changed settings.
 */
export function openSamePeople({ year, month, timesheet, settings, onSettings }) {
  let current = settings;
  const box = h("div", { class: "same-people" }, h("p", { class: "muted" }, "Se citesc listele lunii…"));
  const error = (err) => h("p", { class: "form-error", role: "alert" }, String(err));

  const change = async (next) => {
    try {
      current = await next;
      await onSettings(current);
    } catch (err) {
      box.prepend(error(err));
      return;
    }
    await draw();
  };
  const link = (a, b) => change(api.peopleLink(current, a, b));
  const unlink = (name) => change(api.peopleUnlink(current, name));

  async function draw() {
    let people;
    try {
      people = await api.monthPeople(timesheet, year, month, current);
    } catch (err) {
      box.replaceChildren(error(err));
      return;
    }
    const links = current.samePeople ?? [];
    const linked = links.length
      ? h("ul", { class: "same-list" }, links.map((group) => h("li", {},
          group.names.flatMap((name, i) => [i ? h("span", { class: "same-eq" }, "=") : null,
            h("span", { class: "same-name" }, h("b", {}, name),
              h("button", { class: "btn ghost small", type: "button", title: "Scoate numele din legătură", onclick: () => unlink(name) }, "✕"))]))))
      : h("p", { class: "muted" }, "Niciun nume legat încă.");

    const alike = people.alike.length
      ? h("ul", { class: "same-list" }, people.alike.map(([a, b]) => h("li", {}, named(a), h("span", { class: "same-eq" }, "↔"), named(b),
          h("button", { class: "btn small primary", type: "button", onclick: () => link(a.name, b.name) }, "Sunt aceeași persoană"))))
      : h("p", { class: "muted" }, "Nicio propunere în luna aceasta.");

    // Every name of the month, once, with its list: for linking two names nothing proposed.
    const origins = people.rows.flatMap((row) => row.origins).sort((x, y) => x.name.localeCompare(y.name, "ro"));
    const pick = () => h("select", {}, h("option", { value: "" }, "— alege un nume —"),
      origins.map((o, i) => h("option", { value: i }, `${o.name} · ${SOURCES[o.group] ?? o.group}`)));
    const first = pick();
    const second = pick();
    const problem = h("p", { class: "form-error", role: "alert" });
    const byHand = h("div", { class: "same-pick" }, first, h("span", { class: "same-eq" }, "="), second,
      h("button", { class: "btn small primary", type: "button", onclick: () => {
        const [a, b] = [origins[first.value], origins[second.value]];
        if (!a || !b) return problem.replaceChildren("Alege cele două nume.");
        const row = (o) => people.rows.findIndex((r) => r.origins.includes(o));
        if (row(a) === row(b)) return problem.replaceChildren("Cele două nume sunt deja un singur rând în Excel.");
        link(a.name, b.name);
      } }, "Leagă"), problem);

    const merged = people.rows.filter((row) => row.origins.length > 1);
    const together = merged.length
      ? h("ul", { class: "same-list" }, merged.map((row) => h("li", {}, h("b", {}, row.name), h("span", { class: "same-eq" }, "←"),
          row.origins.flatMap((o, i) => [i ? h("span", { class: "same-eq" }, "+") : null, named(o)]))))
      : h("p", { class: "muted" }, "Nimeni nu e pe mai multe liste în luna aceasta.");

    box.replaceChildren(
      h("p", { class: "muted" }, "Când o persoană e scrisă diferit în liste (tahograf, Categoria B, Birou, Garaj, Oraș), leagă aici numele ei: în Excel apare pe un singur rând, ca și cum ar fi scrisă la fel. Legăturile rămân pentru toate lunile."),
      section("Pot fi aceeași persoană", "Nume din liste diferite cu același nume de familie.", alike),
      section("Leagă două nume", null, byHand),
      section("Legate de mână", "✕ scoate un nume din legătură.", linked),
      section("Un singur rând în Excel", "Tahograful și Categoria B se adună pe același rând; un nume din Birou, Garaj sau Oraș legat de ele nu mai are rând separat (rămâne cel de pe tahograf sau din Categoria B).", together));
  }

  draw();
  return showDialog({ title: `Aceeași persoană · ${MONTHS[month - 1]} ${year}`, body: box, wide: true });
}
