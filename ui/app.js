"use strict";

// ------------------------------------------------------------------ Tauri köprüsü
// Tauri içinde window.__TAURI__ hazır gelir. Tarayıcıda açılırsa (tasarım önizlemesi)
// sahte bir arka uç kullanılır; böylece arayüz Rust derlemeden de denenebilir.
const tauri = window.__TAURI__;
const invoke = tauri ? tauri.core.invoke : mockInvoke;
const listen = tauri ? tauri.event.listen : () => {};

const DAY_SHORT = ["Pzt", "Sal", "Çar", "Per", "Cum", "Cmt", "Paz"];
const DAY_LONG = ["Pazartesi", "Salı", "Çarşamba", "Perşembe", "Cuma", "Cumartesi", "Pazar"];
const MONTHS = ["Ocak", "Şubat", "Mart", "Nisan", "Mayıs", "Haziran", "Temmuz", "Ağustos", "Eylül", "Ekim", "Kasım", "Aralık"];

const $ = (id) => document.getElementById(id);

let state = null;
let lastScheduleKey = "";
let lastSoundsKey = "";
let editingId = null;
let formDays = new Set();
let volumeDragging = false;

// ------------------------------------------------------------------ yardımcılar

function h(tag, attrs = {}, ...children) {
  const el = document.createElement(tag);
  for (const [k, v] of Object.entries(attrs)) {
    if (v === false || v == null) continue;
    if (k === "class") el.className = v;
    else if (k.startsWith("on")) el.addEventListener(k.slice(2), v);
    else if (k === "text") el.textContent = v;
    else el.setAttribute(k, v === true ? "" : v);
  }
  for (const c of children.flat()) {
    if (c == null || c === false) continue;
    el.append(c instanceof Node ? c : document.createTextNode(String(c)));
  }
  return el;
}

let toastTimer = null;
function toast(msg, isError = false) {
  const t = $("toast");
  t.textContent = msg;
  t.classList.toggle("error", isError);
  t.classList.remove("hidden");
  clearTimeout(toastTimer);
  toastTimer = setTimeout(() => t.classList.add("hidden"), isError ? 6000 : 4000);
}

async function call(cmd, args) {
  try {
    return await invoke(cmd, args);
  } catch (e) {
    toast(String(e), true);
    throw e;
  }
}

function pad(n) { return String(n).padStart(2, "0"); }

function parseLocal(iso) {
  // "YYYY-MM-DDTHH:MM:SS" yerel saat olarak
  const [d, t] = iso.split("T");
  const [y, m, day] = d.split("-").map(Number);
  const [hh, mm, ss] = t.split(":").map(Number);
  return new Date(y, m - 1, day, hh, mm, ss);
}

function humanizeSeconds(s) {
  if (s < 60) return `${s} sn sonra`;
  const m = Math.floor(s / 60);
  if (m < 60) return `${m} dk ${pad(s % 60)} sn sonra`;
  const hrs = Math.floor(m / 60);
  if (hrs < 24) return `${hrs} sa ${m % 60} dk sonra`;
  const days = Math.floor(hrs / 24);
  return `${days} gün ${hrs % 24} sa sonra`;
}

function daysText(days) {
  const s = [...days].sort().join(",");
  if (s === "0,1,2,3,4") return "Hafta içi";
  if (s === "0,1,2,3,4,5,6") return "Her gün";
  if (s === "5,6") return "Hafta sonu";
  return null;
}

// ------------------------------------------------------------------ çizim

function renderClock() {
  if (!state) return;
  const now = parseLocal(state.now);
  $("clock").textContent = `${pad(now.getHours())}:${pad(now.getMinutes())}:${pad(now.getSeconds())}`;
  const wd = (now.getDay() + 6) % 7;
  $("date").textContent = `${now.getDate()} ${MONTHS[now.getMonth()]} ${now.getFullYear()}, ${DAY_LONG[wd]}`;

  const next = state.next;
  if (state.schedule.paused) {
    $("next-time").textContent = "—";
    $("next-name").textContent = "Tatil modu";
    $("next-in").textContent = "Ziller durduruldu";
  } else if (next) {
    const at = parseLocal(next.at);
    $("next-time").textContent = `${pad(at.getHours())}:${pad(at.getMinutes())}`;
    $("next-name").textContent = next.label || "Zil";
    const sameDay = at.toDateString() === now.toDateString();
    const dayPart = sameDay ? "" : `${DAY_LONG[(at.getDay() + 6) % 7]} · `;
    $("next-in").textContent = dayPart + humanizeSeconds(Math.max(0, next.seconds));
  } else {
    $("next-time").textContent = "—";
    $("next-name").textContent = "";
    $("next-in").textContent = "Programlanmış zil yok";
  }

  $("stop").classList.toggle("hidden", !state.playing);
  $("paused-banner").classList.toggle("hidden", !state.schedule.paused);
  $("paused").checked = state.schedule.paused;
  if (!volumeDragging) $("volume").value = Math.round(state.schedule.volume * 100);
}

function renderBells() {
  const list = $("bells");
  list.replaceChildren();
  const bells = state.schedule.bells;
  $("bells-empty").classList.toggle("hidden", bells.length > 0);
  const sounds = new Set(state.sounds);
  const nextLabelTime = state.next ? parseLocal(state.next.at) : null;
  const nextHM = nextLabelTime ? `${pad(nextLabelTime.getHours())}:${pad(nextLabelTime.getMinutes())}` : null;

  for (const b of bells) {
    const missing = !sounds.has(b.sound);
    const preset = daysText(b.days);
    const toggle = h("input", {
      type: "checkbox",
      class: "switch",
      title: b.enabled ? "Açık" : "Kapalı",
      "aria-label": `${b.label || b.time} açık/kapalı`,
      onchange: async (e) => {
        await call("toggle_bell", { id: b.id, enabled: e.target.checked });
        refresh(true);
      },
    });
    toggle.checked = b.enabled;

    list.append(
      h("div", { class: `bell${b.enabled ? "" : " off"}${b.enabled && nextHM === b.time && state.next.label === b.label ? " is-next" : ""}` },
        h("div", { class: "bell-time", text: b.time }),
        h("div", {},
          h("div", { class: "bell-name", text: b.label || "Zil" }),
          h("div", { class: "bell-meta" },
            preset
              ? h("span", { text: preset })
              : h("span", { class: "days" }, DAY_SHORT.map((d, i) => h("span", { class: `day${b.days.includes(i) ? " on" : ""}`, text: d }))),
            h("span", { class: `bell-sound${missing ? " missing" : ""}`, title: b.sound, text: missing ? `⚠ ${b.sound} (bulunamadı)` : `♪ ${b.sound}` }),
          ),
        ),
        h("div", { class: "bell-actions" },
          h("button", { class: "icon-btn", type: "button", title: "Dinle", onclick: () => call("play_sound", { name: b.sound }).then(() => refresh()) }, "▶"),
          h("button", { class: "icon-btn", type: "button", title: "Düzenle", onclick: () => openDialog(b) }, "✎"),
          h("button", {
            class: "icon-btn danger", type: "button", title: "Sil",
            onclick: async () => {
              if (!confirm(`"${b.label || b.time}" zili silinsin mi?`)) return;
              await call("delete_bell", { id: b.id });
              refresh(true);
            },
          }, "✕"),
          toggle,
        ),
      ),
    );
  }
}

function renderSounds() {
  const ul = $("sounds");
  ul.replaceChildren();
  $("sounds-empty").classList.toggle("hidden", state.sounds.length > 0);
  for (const name of state.sounds) {
    ul.append(
      h("li", {},
        h("button", { class: "icon-btn", type: "button", title: "Dinle", onclick: () => call("play_sound", { name }).then(() => refresh()) }, "▶"),
        h("span", { class: "name", title: name, text: name }),
        h("button", {
          class: "icon-btn danger", type: "button", title: "Sil",
          onclick: async () => {
            if (!confirm(`"${name}" kütüphaneden silinsin mi?`)) return;
            await call("delete_sound", { name });
            refresh(true);
          },
        }, "✕"),
      ),
    );
  }
  fillSoundSelect();
}

async function refresh(force = false) {
  state = await invoke("get_state");
  renderClock();
  const sk = JSON.stringify(state.schedule.bells) + "|" + JSON.stringify(state.next && state.next.at);
  const so = JSON.stringify(state.sounds);
  if (force || sk !== lastScheduleKey || so !== lastSoundsKey) {
    lastScheduleKey = sk;
    renderBells();
  }
  if (force || so !== lastSoundsKey) {
    lastSoundsKey = so;
    renderSounds();
  }
}

// ------------------------------------------------------------------ form

function fillSoundSelect(selected) {
  const sel = $("f-sound");
  const current = selected ?? sel.value;
  sel.replaceChildren(
    h("option", { value: "", text: state.sounds.length ? "— Ses seçin —" : "— Önce bir ses ekleyin —" }),
    ...state.sounds.map((s) => h("option", { value: s, text: s })),
  );
  if (current && state.sounds.includes(current)) sel.value = current;
}

function renderDayPicker() {
  const wrap = $("f-days");
  wrap.replaceChildren(
    ...DAY_SHORT.map((d, i) =>
      h("button", {
        type: "button",
        "aria-pressed": formDays.has(i) ? "true" : "false",
        title: DAY_LONG[i],
        onclick: () => {
          formDays.has(i) ? formDays.delete(i) : formDays.add(i);
          renderDayPicker();
        },
      }, d),
    ),
  );
}

function openDialog(bell) {
  editingId = bell ? bell.id : null;
  $("bell-dialog-title").textContent = bell ? "Zili düzenle" : "Zil ekle";
  $("f-label").value = bell ? bell.label : "";
  $("f-time").value = bell ? bell.time : "";
  formDays = new Set(bell ? bell.days : [0, 1, 2, 3, 4]);
  renderDayPicker();
  fillSoundSelect(bell ? bell.sound : (state.sounds.length === 1 ? state.sounds[0] : ""));
  $("f-error").textContent = "";
  $("bell-dialog").showModal();
  setTimeout(() => (bell ? $("f-label") : $("f-time")).focus(), 30);
}

async function importSound() {
  const name = await call("import_sound");
  if (name) {
    toast(`"${name}" eklendi`);
    await refresh(true);
  }
  return name;
}

// ------------------------------------------------------------------ olaylar

$("add-bell").addEventListener("click", () => openDialog(null));
$("add-sound").addEventListener("click", importSound);
$("f-cancel").addEventListener("click", () => $("bell-dialog").close());

$("f-sound-add").addEventListener("click", async () => {
  const name = await importSound();
  if (name) fillSoundSelect(name);
});

$("f-sound-test").addEventListener("click", () => {
  const name = $("f-sound").value;
  if (name) call("play_sound", { name });
});

document.querySelectorAll(".presets button").forEach((btn) =>
  btn.addEventListener("click", () => {
    const p = btn.dataset.preset;
    formDays = new Set(p === "weekdays" ? [0, 1, 2, 3, 4] : p === "all" ? [0, 1, 2, 3, 4, 5, 6] : []);
    renderDayPicker();
  }),
);

$("bell-form").addEventListener("submit", async (e) => {
  e.preventDefault();
  const input = {
    label: $("f-label").value.trim(),
    time: $("f-time").value,
    days: [...formDays].sort(),
    sound: $("f-sound").value,
    enabled: true,
  };
  if (!input.time) return ($("f-error").textContent = "Saat seçin.");
  if (!input.days.length) return ($("f-error").textContent = "En az bir gün seçin.");
  if (!input.sound) return ($("f-error").textContent = "Bir ses seçin ya da Yeni… ile ekleyin.");
  if (!input.label) input.label = `Zil ${input.time}`;
  try {
    if (editingId) {
      const existing = state.schedule.bells.find((b) => b.id === editingId);
      input.enabled = existing ? existing.enabled : true;
      await invoke("update_bell", { id: editingId, input });
    } else {
      await invoke("add_bell", { input });
    }
    $("bell-dialog").close();
    refresh(true);
  } catch (err) {
    $("f-error").textContent = String(err);
  }
});

$("paused").addEventListener("change", async (e) => {
  await call("set_paused", { paused: e.target.checked });
  refresh(true);
});

$("volume").addEventListener("input", () => (volumeDragging = true));
$("volume").addEventListener("change", async (e) => {
  volumeDragging = false;
  await call("set_volume", { volume: Number(e.target.value) / 100 });
});

$("stop").addEventListener("click", async () => {
  await call("stop_sound");
  refresh();
});

listen("bell-rang", (ev) => {
  toast(`🔔 ${ev.payload.label || "Zil"} çalıyor`);
  refresh();
});
listen("bell-error", (ev) => toast(String(ev.payload), true));

refresh(true);
setInterval(() => refresh(), 1000);

// ------------------------------------------------------------------ tarayıcı önizlemesi
function mockInvoke(cmd, args = {}) {
  const m = (window.__mock ||= {
    schedule: {
      paused: false,
      volume: 0.8,
      bells: [
        { id: "a", label: "1. Ders başlangıcı", time: "08:30", days: [0, 1, 2, 3, 4], sound: "ders-zili.mp3", enabled: true },
        { id: "b", label: "1. Teneffüs", time: "09:10", days: [0, 1, 2, 3, 4], sound: "teneffus.mp3", enabled: true },
        { id: "c", label: "Öğle arası", time: "12:20", days: [0, 1, 2, 3, 4], sound: "ogle-muzigi.mp3", enabled: true },
        { id: "d", label: "Cumartesi kursu", time: "10:00", days: [5], sound: "ders-zili.mp3", enabled: false },
        { id: "e", label: "İstiklal Marşı", time: "16:40", days: [4], sound: "istiklal-marsi.mp3", enabled: true },
      ],
    },
    sounds: ["ders-zili.mp3", "istiklal-marsi.mp3", "ogle-muzigi.mp3", "teneffus.mp3"],
  });
  const now = new Date();
  const iso = (d) => `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())}T${pad(d.getHours())}:${pad(d.getMinutes())}:${pad(d.getSeconds())}`;
  switch (cmd) {
    case "get_state": {
      const t = new Date(now); t.setHours(12, 20, 0, 0);
      if (t < now) t.setDate(t.getDate() + 1);
      return Promise.resolve({
        schedule: m.schedule, sounds: m.sounds, playing: false, now: iso(now),
        next: { at: iso(t), label: "Öğle arası", seconds: Math.round((t - now) / 1000) },
      });
    }
    case "add_bell":
      m.schedule.bells.push({ id: String(Math.random()), ...args.input });
      m.schedule.bells.sort((a, b) => a.time.localeCompare(b.time));
      return Promise.resolve();
    case "update_bell":
      Object.assign(m.schedule.bells.find((b) => b.id === args.id), args.input);
      return Promise.resolve();
    case "toggle_bell":
      m.schedule.bells.find((b) => b.id === args.id).enabled = args.enabled;
      return Promise.resolve();
    case "delete_bell":
      m.schedule.bells = m.schedule.bells.filter((b) => b.id !== args.id);
      return Promise.resolve();
    case "set_paused": m.schedule.paused = args.paused; return Promise.resolve();
    case "set_volume": m.schedule.volume = args.volume; return Promise.resolve();
    case "import_sound": return Promise.resolve(null);
    default: return Promise.resolve();
  }
}
