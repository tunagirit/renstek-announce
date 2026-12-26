"use strict";

// ------------------------------------------------------------------ Tauri köprüsü
// Tauri içinde window.__TAURI__ hazır gelir. Tarayıcıda açılırsa (tasarım önizlemesi)
// sahte bir arka uç kullanılır; böylece arayüz Rust derlemeden de denenebilir.
const tauri = window.__TAURI__;
const invoke = tauri ? tauri.core.invoke : mockInvoke;
const listen = tauri ? tauri.event.listen : () => {};

// Tarayıcının (Windows'ta Edge) sağ tık menüsü masaüstünde açılmasın; yazı alanında kes/kopyala/yapıştır için kalır
if (!/Android|iPhone|iPad/.test(navigator.userAgent)) {
  document.addEventListener("contextmenu", (e) => { if (!e.target.closest("input[type=text], textarea")) e.preventDefault(); });
}

const DEFAULT_PORT = 47800;
const DAY_SHORT = ["Pzt", "Sal", "Çar", "Per", "Cum", "Cmt", "Paz"];
const DAY_LONG = ["Pazartesi", "Salı", "Çarşamba", "Perşembe", "Cuma", "Cumartesi", "Pazar"];
const MONTHS = ["Ocak", "Şubat", "Mart", "Nisan", "Mayıs", "Haziran", "Temmuz", "Ağustos", "Eylül", "Ekim", "Kasım", "Aralık"];

const $ = (id) => document.getElementById(id);

let info = null;      // get_app_info: mod, cihaz adı, bağlantı bilgisi
let state = null;     // get_state: zil programı ve durum
let lastScheduleKey = "";
let lastSoundsKey = "";
let editingId = null;
let formDays = new Set();
let volumeDragging = false;
let pollTimer = null;
let refreshing = false;

// ------------------------------------------------------------------ yardımcılar

function h(tag, attrs = {}, ...children) {
  const el = document.createElement(tag);
  for (const [k, v] of Object.entries(attrs)) {
    if (v === false || v == null) continue;
    if (k === "class") el.className = v;
    else if (k.startsWith("on")) el.addEventListener(k.slice(2), v);
    else if (k === "text") el.textContent = v;
    else if (k === "value") el.value = v;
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
  return `${Math.floor(hrs / 24)} gün ${hrs % 24} sa sonra`;
}

function daysText(days) {
  const s = [...days].sort().join(",");
  if (s === "0,1,2,3,4") return "Hafta içi";
  if (s === "0,1,2,3,4,5,6") return "Her gün";
  if (s === "5,6") return "Hafta sonu";
  return null;
}

const isRemote = () => info && info.mode === "remote";
const isMain = () => info && info.mode === "main";

// ------------------------------------------------------------------ ekranlar

async function boot() {
  info = await invoke("get_app_info");
  if (!info.mode) showSetup();
  else showApp();
}

function showSetup() {
  stopPolling();
  $("app").classList.add("hidden");
  $("setup").classList.remove("hidden");
  $("setup-choose").classList.remove("hidden");
  $("setup-remote").classList.add("hidden");
}

function showApp() {
  $("setup").classList.add("hidden");
  $("app").classList.remove("hidden");
  lastScheduleKey = lastSoundsKey = "";
  renderModeChrome();
  refresh(true);
  startPolling();
}

function startPolling() {
  stopPolling();
  pollTimer = setInterval(() => refresh(), 1000);
}
function stopPolling() {
  if (pollTimer) clearInterval(pollTimer);
  pollTimer = null;
}

function renderModeChrome() {
  const badge = $("mode-badge");
  if (isMain()) {
    badge.textContent = `Ana ünite · ${info.device_name}`;
    badge.className = "mode-badge main";
    $("footer").textContent = "Ana ünite: pencereyi kapatınca uygulama sistem tepsisinde çalışmaya devam eder. · Renstek Otomasyon Yazılım";
    $("sounds-hint").textContent = "MP3, WAV, OGG, FLAC veya M4A. Dosyalar uygulamanın içine kopyalanır.";
    const m = info.main;
    $("link-card").classList.remove("hidden");
    if (m && !m.server_error) {
      $("link-addr").textContent = m.ips.length ? `${m.ips[0]}:${m.port}` : `port ${m.port}`;
      $("link-pin").textContent = m.key;
    } else {
      $("link-addr").textContent = "Kapalı";
      $("link-pin").textContent = "—";
    }
  } else {
    const r = info.remote || {};
    badge.textContent = `Kumanda → ${r.name || r.host || "?"}`;
    badge.className = "mode-badge remote";
    $("footer").textContent = `Uzaktan kumanda: ${r.name || ""} (${r.host}:${r.port}) ana ünitesini yönetiyorsunuz. ▶ sesi ana ünitenin hoparlöründe çalar. · Renstek Otomasyon Yazılım`;
    $("sounds-hint").textContent = "Bu cihazdan seçtiğiniz dosya ana üniteye yüklenir. MP3, WAV, OGG, FLAC veya M4A.";
    $("link-card").classList.add("hidden");
  }
}

// ------------------------------------------------------------------ bağlantı kutusu (kurulum + ayarlar)

function buildConnectBox(container) {
  container.replaceChildren();
  const list = h("ul", { class: "found" });
  const status = h("p", { class: "hint" });
  const host = h("input", { type: "text", placeholder: "ör. 192.168.1.20", autocomplete: "off", inputmode: "decimal" });
  const port = h("input", { type: "number", value: String(DEFAULT_PORT), min: "1", max: "65535" });
  const key = h("input", { type: "text", placeholder: "6 haneli PIN", maxlength: "6", inputmode: "numeric", autocomplete: "off", class: "pin-input" });
  const err = h("p", { class: "form-error" });
  const connectBtn = h("button", { class: "btn primary", type: "button" }, "Bağlan");

  const scanBtn = h("button", { class: "btn", type: "button" }, "🔍 Ağda ana ünite ara");
  scanBtn.addEventListener("click", async () => {
    scanBtn.disabled = true;
    status.textContent = "Aranıyor…";
    list.replaceChildren();
    try {
      const units = await invoke("discover_units");
      status.textContent = units.length
        ? "Bulunan üniteler — birine dokunup PIN'i girin:"
        : "Ağda ana ünite bulunamadı. IP adresini elle yazabilirsiniz.";
      for (const u of units) {
        list.append(
          h("li", {},
            h("button", {
              type: "button",
              class: "found-item",
              onclick: (ev) => {
                host.value = u.host;
                port.value = String(u.port);
                list.querySelectorAll(".found-item").forEach((b) => b.classList.remove("sel"));
                ev.currentTarget.classList.add("sel");
                key.focus();
              },
            },
              h("b", { text: u.name }),
              h("span", { text: `${u.host}:${u.port} · v${u.version}` }),
            ),
          ),
        );
      }
    } catch (e) {
      status.textContent = String(e);
    } finally {
      scanBtn.disabled = false;
    }
  });

  connectBtn.addEventListener("click", async () => {
    err.textContent = "";
    const target = { host: host.value.trim(), port: Number(port.value) || DEFAULT_PORT, key: key.value.trim() };
    if (!target.host) return (err.textContent = "IP adresini yazın ya da ağda arayın.");
    if (!/^\d{6}$/.test(target.key)) return (err.textContent = "PIN 6 haneli olmalı.");
    connectBtn.disabled = true;
    connectBtn.textContent = "Bağlanıyor…";
    try {
      info = await invoke("set_mode", { mode: "remote", target });
      $("settings-dialog").close();
      toast(`${info.remote.name || target.host} ana ünitesine bağlandı`);
      showApp();
    } catch (e) {
      err.textContent = String(e);
    } finally {
      connectBtn.disabled = false;
      connectBtn.textContent = "Bağlan";
    }
  });
  key.addEventListener("keydown", (e) => { if (e.key === "Enter") connectBtn.click(); });

  container.append(
    scanBtn, status, list,
    h("div", { class: "connect-grid" },
      h("label", { class: "field" }, h("span", { text: "IP adresi" }), host),
      h("label", { class: "field port" }, h("span", { text: "Port" }), port),
    ),
    h("label", { class: "field" }, h("span", { text: "PIN" }), key),
    err,
    connectBtn,
  );
  scanBtn.click();
}

$("choose-main").addEventListener("click", async () => {
  try {
    info = await call("set_mode", { mode: "main" });
    toast("Ana ünite modu açıldı");
    showApp();
  } catch (_) {}
});

$("choose-remote").addEventListener("click", () => {
  $("setup-choose").classList.add("hidden");
  $("setup-remote").classList.remove("hidden");
  buildConnectBox($("connect-box"));
});

$("setup-back").addEventListener("click", showSetup);

// ------------------------------------------------------------------ ayarlar

$("open-settings").addEventListener("click", async () => {
  info = await invoke("get_app_info");
  $("settings-main").classList.toggle("hidden", !isMain());
  $("settings-remote").classList.toggle("hidden", !isRemote());
  if (isMain()) {
    $("s-name").value = info.device_name;
    const m = info.main || {};
    $("s-ip").textContent = (m.ips && m.ips.join(", ")) || "bulunamadı";
    $("s-port").textContent = m.port ?? "—";
    $("s-pin").textContent = m.key ?? "—";
    $("s-server-error").textContent = m.server_error ? `Sunucu açılamadı: ${m.server_error}` : "";
    $("s-mode-text").textContent = "Bu cihaz ana ünite: zilleri çalar ve ağdan yönetilebilir.";
  } else {
    const r = info.remote || {};
    $("s-r-name").textContent = r.name || "—";
    $("s-r-addr").textContent = `${r.host}:${r.port}`;
    buildConnectBox($("settings-connect"));
    $("s-mode-text").textContent = "Bu cihaz uzaktan kumanda: zil çalmaz, ana üniteyi yönetir.";
  }
  renderUpdate();
  $("s-version").textContent = `Renstek Announce v${info.version} · ${info.platform}`;
  $("settings-dialog").showModal();
});

$("settings-close").addEventListener("click", () => $("settings-dialog").close());

$("s-name-save").addEventListener("click", async () => {
  await call("set_device_name", { name: $("s-name").value });
  info = await invoke("get_app_info");
  renderModeChrome();
  toast("Ünite adı kaydedildi");
});

$("s-pin-new").addEventListener("click", async () => {
  if (!confirm("Yeni PIN üretilsin mi? Bağlı kumandaların yeni PIN ile tekrar bağlanması gerekir.")) return;
  const key = await call("regen_key");
  $("s-pin").textContent = key;
  info = await invoke("get_app_info");
  renderModeChrome();
});

$("s-change-mode").addEventListener("click", async () => {
  const msg = isMain()
    ? "Mod değiştirilsin mi? Bu cihaz ana ünite olmaktan çıkar ve ZİLLER ÇALMAZ. Zil programı silinmez; tekrar ana ünite seçerseniz geri gelir."
    : "Mod değiştirilsin mi? Bu cihazın ana üniteyle bağlantısı kesilir.";
  if (!confirm(msg)) return;
  info = await call("set_mode", { mode: null });
  $("settings-dialog").close();
  showSetup();
});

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

function playTitle() {
  return isRemote() ? "Ana ünitede çal" : "Dinle";
}

function renderBells() {
  const list = $("bells");
  list.replaceChildren();
  const bells = state.schedule.bells;
  $("bells-empty").classList.toggle("hidden", bells.length > 0);
  const sounds = new Set(state.sounds);
  const nextAt = state.next ? parseLocal(state.next.at) : null;
  const nextHM = nextAt ? `${pad(nextAt.getHours())}:${pad(nextAt.getMinutes())}` : null;

  for (const b of bells) {
    const missing = !sounds.has(b.sound);
    const preset = daysText(b.days);
    const toggle = h("input", {
      type: "checkbox",
      class: "switch",
      title: b.enabled ? "Açık" : "Kapalı",
      "aria-label": `${b.label || b.time} açık/kapalı`,
      onchange: async (e) => {
        await call("toggle_bell", { id: b.id, enabled: e.target.checked }).catch(() => {});
        refresh(true);
      },
    });
    toggle.checked = b.enabled;
    const isNext = b.enabled && nextHM === b.time && state.next.label === b.label;

    list.append(
      h("div", { class: `bell${b.enabled ? "" : " off"}${isNext ? " is-next" : ""}` },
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
          h("button", { class: "icon-btn", type: "button", title: playTitle(), onclick: () => call("play_sound", { name: b.sound }).then(() => refresh()).catch(() => {}) }, "▶"),
          h("button", { class: "icon-btn", type: "button", title: "Düzenle", onclick: () => openDialog(b) }, "✎"),
          h("button", {
            class: "icon-btn danger", type: "button", title: "Sil",
            onclick: async () => {
              if (!confirm(`"${b.label || b.time}" zili silinsin mi?`)) return;
              await call("delete_bell", { id: b.id }).catch(() => {});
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
        h("button", { class: "icon-btn", type: "button", title: playTitle(), onclick: () => call("play_sound", { name }).then(() => refresh()).catch(() => {}) }, "▶"),
        h("span", { class: "name", title: name, text: name }),
        h("button", {
          class: "icon-btn danger", type: "button", title: "Sil",
          onclick: async () => {
            if (!confirm(`"${name}" kütüphaneden silinsin mi?`)) return;
            await call("delete_sound", { name }).catch(() => {});
            refresh(true);
          },
        }, "✕"),
      ),
    );
  }
  fillSoundSelect();
}

async function refresh(force = false) {
  if (refreshing && !force) return;
  refreshing = true;
  try {
    state = await invoke("get_state");
    $("offline-banner").classList.add("hidden");
  } catch (e) {
    if (isRemote()) $("offline-banner").classList.remove("hidden");
    refreshing = false;
    return;
  }
  refreshing = false;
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

// ------------------------------------------------------------------ zil formu

function fillSoundSelect(selected) {
  if (!state) return;
  const sel = $("f-sound");
  const current = selected ?? sel.value;
  sel.replaceChildren(
    h("option", { value: "", text: state.sounds.length ? "— Ses seçin —" : "— Önce bir ses ekleyin —" }),
    ...state.sounds.map((s) => h("option", { value: s, text: s })),
  );
  if (current && state.sounds.includes(current)) sel.value = current;
}

function renderDayPicker() {
  $("f-days").replaceChildren(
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
  if (isRemote()) toast("Dosya ana üniteye yükleniyor…");
  const name = await call("import_sound").catch(() => null);
  if (name) {
    toast(`"${name}" eklendi`);
    await refresh(true);
  }
  return name;
}

$("add-bell").addEventListener("click", () => openDialog(null));
$("add-sound").addEventListener("click", importSound);
$("f-cancel").addEventListener("click", () => $("bell-dialog").close());

$("f-sound-add").addEventListener("click", async () => {
  const name = await importSound();
  if (name) fillSoundSelect(name);
});

$("f-sound-test").addEventListener("click", () => {
  const name = $("f-sound").value;
  if (name) call("play_sound", { name }).catch(() => {});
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
  await call("set_paused", { paused: e.target.checked }).catch(() => {});
  refresh(true);
});

$("volume").addEventListener("input", () => (volumeDragging = true));
$("volume").addEventListener("change", async (e) => {
  volumeDragging = false;
  await call("set_volume", { volume: Number(e.target.value) / 100 }).catch(() => {});
});

$("stop").addEventListener("click", async () => {
  await call("stop_sound").catch(() => {});
  refresh();
});

// ------------------------------------------------------------------ güncelleme
// info.update: launcher (Renstek Launcher yapar) | install | page (indirme sayfası açılır) | none

const upd = { version: null, busy: false, percent: null, later: null, note: "" };

function renderUpdate() {
  const how = info ? info.update : "none", v = upd.version;
  const loading = upd.percent == null ? "Güncelleme başlatılıyor…" : upd.percent < 100 ? `İndiriliyor… %${upd.percent}` : "Kuruluyor… Uygulama birazdan yeniden açılacak.";
  const label = how === "page" ? "İndirme sayfasını aç" : "Güncelle";
  $("update-banner").classList.toggle("hidden", !v || (upd.later === v && !upd.busy));
  $("update-text").textContent = upd.busy ? loading : `Yeni sürüm hazır: v${v}`;
  $("update-go").textContent = label;
  $("update-go").classList.toggle("hidden", upd.busy);
  $("update-later").classList.toggle("hidden", upd.busy);
  $("s-update").classList.toggle("hidden", !how || how === "none");
  $("s-update-text").textContent = how === "launcher" ? "Güncellemeleri Renstek Launcher yapar."
    : upd.busy ? loading : v ? `Yeni sürüm hazır: v${v}` : upd.note || `Kurulu sürüm: v${info?.version}`;
  $("s-update-btn").classList.toggle("hidden", how === "launcher" || upd.busy);
  $("s-update-btn").textContent = v ? label : "Güncellemeleri denetle";
}

async function checkUpdate(quiet) {
  if (upd.busy || !info || !["install", "page"].includes(info.update)) return;
  try {
    upd.version = await invoke("update_check");
    upd.note = upd.version ? "" : "Uygulama güncel.";
  } catch (e) {
    if (!quiet) upd.note = String(e);
  }
  renderUpdate();
}

async function installUpdate() {
  if (upd.busy) return;
  if (info.update === "install") {
    const s = isMain() && state && !state.schedule.paused && state.next ? state.next.seconds : null;
    const soon = s != null && s < 600 ? ` DİKKAT: sıradaki zil ${humanizeSeconds(s)}.` : "";
    const msg = isMain()
      ? `v${upd.version} kurulsun mu? Uygulama kapanıp yeniden açılır; bu sürede ZİL ÇALMAZ.${soon}`
      : `v${upd.version} kurulsun mu? Uygulama kapanıp yeniden açılır.`;
    if (!confirm(msg)) return;
    upd.busy = true;
    upd.percent = null;
    renderUpdate();
  }
  await call("update_install").catch(() => {});
  upd.busy = false;
  renderUpdate();
}

listen("update-progress", (ev) => {
  upd.percent = ev.payload.percent;
  renderUpdate();
});
$("update-go").addEventListener("click", installUpdate);
$("update-later").addEventListener("click", () => { upd.later = upd.version; renderUpdate(); });
$("s-update-btn").addEventListener("click", async () => {
  if (upd.version) return installUpdate();
  $("s-update-text").textContent = "Denetleniyor…";
  $("s-update-btn").disabled = true;
  await checkUpdate(false);
  $("s-update-btn").disabled = false;
});
// ana ünite aylarca açık kalabilir: açılışta ve günde bir denetle
async function dailyUpdateCheck() {
  info = await invoke("get_app_info");   // Launcher sonradan kurulmuş ya da kaldırılmış olabilir
  if (info.update === "launcher") { upd.version = null; renderUpdate(); }
  await checkUpdate(true);
}
setTimeout(() => dailyUpdateCheck().catch(() => {}), 5000);
setInterval(() => dailyUpdateCheck().catch(() => {}), 24 * 3600 * 1000);

listen("bell-rang", (ev) => {
  toast(`🔔 ${ev.payload.label || "Zil"} çalıyor`);
  refresh();
});
listen("bell-error", (ev) => toast(String(ev.payload), true));

boot();

// ------------------------------------------------------------------ tarayıcı önizlemesi
// ?mode=main | ?mode=remote | (boş: kurulum ekranı)
function mockInvoke(cmd, args = {}) {
  const startMode = new URLSearchParams(location.search).get("mode");
  const m = (window.__mock ||= {
    mode: startMode || null,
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
    sounds: ["Anons gongu.mp3", "Çan.mp3", "Ding dong.mp3", "Melodi.mp3", "Okul zili.mp3", "ders-zili.mp3", "istiklal-marsi.mp3", "ogle-muzigi.mp3", "teneffus.mp3"],
  });
  const now = new Date();
  const iso = (d) => `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())}T${pad(d.getHours())}:${pad(d.getMinutes())}:${pad(d.getSeconds())}`;
  const appInfo = () => ({
    mode: m.mode, version: "0.2.0", device_name: "Okul-Zil-PC", platform: "önizleme", update: new URLSearchParams(location.search).get("update") || "install",
    main: m.mode === "main" ? { ips: ["192.168.1.20"], port: 47800, key: "482913", server_error: null } : null,
    remote: m.mode === "remote" ? { host: "192.168.1.20", port: 47800, name: "Atatürk İlkokulu" } : null,
  });
  switch (cmd) {
    case "get_app_info": return Promise.resolve(appInfo());
    case "set_mode": m.mode = args.mode; return Promise.resolve(appInfo());
    case "update_check": return Promise.resolve("0.3.0");
    case "discover_units":
      return new Promise((r) => setTimeout(() => r([{ name: "Atatürk İlkokulu", host: "192.168.1.20", port: 47800, version: "0.1.0" }]), 600));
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
    case "update_bell": Object.assign(m.schedule.bells.find((b) => b.id === args.id), args.input); return Promise.resolve();
    case "toggle_bell": m.schedule.bells.find((b) => b.id === args.id).enabled = args.enabled; return Promise.resolve();
    case "delete_bell": m.schedule.bells = m.schedule.bells.filter((b) => b.id !== args.id); return Promise.resolve();
    case "set_paused": m.schedule.paused = args.paused; return Promise.resolve();
    case "set_volume": m.schedule.volume = args.volume; return Promise.resolve();
    case "regen_key": return Promise.resolve("120458");
    case "import_sound": return Promise.resolve(null);
    default: return Promise.resolve();
  }
}
