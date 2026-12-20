const icons = {
  menu: '<path d="M5 7h14M5 12h14M5 17h14"/>',
  search: '<circle cx="10.5" cy="10.5" r="5.5"/><path d="m15 15 4 4"/>',
  back: '<path d="m14 5-7 7 7 7M7 12h13"/>',
  close: '<path d="m7 7 10 10M17 7 7 17"/>',
  plus: '<path d="M12 5v14M5 12h14"/>',
  chats: '<path d="M20 11.5a7.5 7.5 0 0 1-7.5 7.5H6l-3 2 1.6-5.3A7.5 7.5 0 0 1 4 12V9.5A5.5 5.5 0 0 1 9.5 4h5A5.5 5.5 0 0 1 20 9.5z"/><path d="M8.5 11h7"/>',
  people: '<rect x="5.5" y="3" width="14.5" height="18" rx="2.5"/><path d="M3 8h4M3 16h4M9.4 16.5a3.6 3.6 0 0 1 7.2 0"/><circle cx="13" cy="9.4" r="2.1"/>',
  calls: '<path d="M6 4 9 3l2 5-2 2c1 2.4 2.6 4 5 5l2-2 5 2-1 3c-.4 1.4-1.6 2.2-3 2C10 19 5 14 4 7c-.2-1.4.6-2.6 2-3Z"/>',
  settings: '<path d="m10 3-.8 2.6-2 .9-2.5-.8L3 8.6l1.9 1.8v2.3L3 14.5l1.7 2.9 2.5-.8 2 .9.8 2.5h3.4l.8-2.5 2-.9 2.5.8 1.7-2.9-1.9-1.8v-2.3l1.9-1.8-1.7-2.9-2.5.8-2-.9-.8-2.6Z"/><circle cx="11.7" cy="11.5" r="3"/>',
  group: '<circle cx="9" cy="8" r="3"/><path d="M3 19v-1a5 5 0 0 1 5-5h2a5 5 0 0 1 5 5v1m1-14a3 3 0 0 1 0 6m1 3a5 5 0 0 1 3 5"/>',
  megaphone: '<path d="m3 9 5-1 11-4v16l-11-4-5-1zM8 16l2 5h3l-2-4m11-7v4"/>',
  channel: '<path d="M4.8 9h4l7.2-3.6a1.5 1.5 0 0 1 2.2 1.3v10.6a1.5 1.5 0 0 1-2.2 1.3L8.8 15h-4A1.8 1.8 0 0 1 3 13.2v-2.4A1.8 1.8 0 0 1 4.8 9Z"/><path d="m6.4 15 1.7 4.3a1.2 1.2 0 0 0 1.1.7h1.3l-1.6-4.9m11.6-5.8a3.7 3.7 0 0 1 0 5.4"/>',
  agent: '<rect x="6" y="6" width="12" height="12" rx="2"/><rect x="9.5" y="9.5" width="5" height="5" rx=".5"/><path d="M2 9h4m-4 6h4m12-6h4m-4 6h4m-13-13v4m6-4v4M9 18v4m6-4v4"/>',
  script: '<path d="m8 6-6 6 6 6m8-12 6 6-6 6m-2-15-4 18"/>',
  sent: '<path d="m4 12 4 4 8-8m-4 8 8-8"/>',
};

const copy = {
  en: {
    dark: "Dark", light: "Light", all: "All", work: "Work", personal: "People",
    projects: "Projects", updates: "Updates", agents: "Agents", emptyFolder: "Empty",
    saved: "Saved messages", empty: "No chats", noMatches: "No results",
    device: "New device: Android 16", search: "Search", clearSearch: "Clear search", back: "Back", main: "Main",
    folders: "Folders", create: "New group or channel", group: "New group", channel: "New channel",
    unreadBefore: "Unread folders before this view", unreadAfter: "Unread folders after this view",
    chats: "Chats", people: "People", calls: "Calls", profile: "Profile", settings: "Settings", agent: "Agent",
    noPeople: "No people", noCalls: "No calls", account: "Account", name: "Name", username: "Username",
    addBio: "Add a bio", addLink: "Add a link", language: "Language", appearance: "Theme",
    devices: "Devices", accounts: "Accounts", pending: "Pending actions", logout: "Log out",
    scriptRequest: "Script request", scriptApproval: "Approval needed", scriptCompleted: "Completed", scriptDeclined: "Declined",
  },
  fa: {
    dark: "تیره", light: "روشن", all: "همه", work: "کار", personal: "افراد",
    projects: "پروژه‌ها", updates: "تازه‌ها", agents: "عامل‌ها", emptyFolder: "خالی",
    saved: "پیام‌های ذخیره‌شده", empty: "گفتگویی نیست", noMatches: "نتیجه‌ای نیست",
    device: "دستگاه جدید: اندروید ۱۶", search: "جست‌وجو", clearSearch: "پاک کردن جستجو", back: "بازگشت", main: "منوی اصلی",
    folders: "پوشه‌ها", create: "گروه یا کانال جدید", group: "گروه جدید", channel: "کانال جدید",
    unreadBefore: "پوشه‌های خوانده‌نشده پیش از این بخش", unreadAfter: "پوشه‌های خوانده‌نشده پس از این بخش",
    chats: "گفتگوها", people: "افراد", calls: "تماس‌ها", profile: "نمایه", settings: "تنظیمات", agent: "عامل",
    noPeople: "کسی نیست", noCalls: "تماسی نیست", account: "حساب", name: "نام", username: "نام کاربری",
    addBio: "افزودن درباره", addLink: "افزودن پیوند", language: "زبان", appearance: "پوسته",
    devices: "دستگاه‌ها", accounts: "حساب‌ها", pending: "کارهای در انتظار", logout: "خروج",
    scriptRequest: "درخواست اسکریپت", scriptApproval: "نیاز به تأیید", scriptCompleted: "انجام شد", scriptDeclined: "رد شد",
  },
};

const samples = [
  ["notes_agent", "Collect the notes from this week's meetings.", "agent", ["work", "agents"]],
  ["sales_agent", "Summarize this week's sales.", "agent", ["work", "agents"]],
  ["Office announcements", "The office opens at nine tomorrow.", "channel", ["updates"]],
  ["Release notes", "A new build is ready for QA.", "channel", ["work", "updates"]],
  ["اخبار تیم", "خلاصهٔ هفتگی منتشر شد.", "channel", ["updates"]],
  ["Product updates", "The December update is available.", "channel", ["work", "updates"]],
  ["Research team and field notes", "The interview notes are ready to read.", "group", ["projects"]],
  ["Customer support", "We closed the remaining requests.", "group", ["work"]],
  ["برنامه‌ریزی تیم", "زمان جلسه به سه‌شنبه تغییر کرد.", "group", ["work", "projects"]],
  ["Operations", "The weekly schedule is up.", "group", ["work"]],
  ["Design feedback", "Please review the new navigation.", "group", ["work", "projects"]],
  ["Launch planning", "The release checklist is ready.", "group", ["work", "projects"]],
  ["yasi", "The handoff is ready whenever you are.", "direct", ["work"]],
  ["nima", "نسخهٔ جدید رو فرستادم.", "direct", ["work", "projects"]],
  ["farid", "The room is booked for Tuesday.", "direct", ["work"]],
  ["tara", "Can you resend the address?", "direct", ["personal"]],
  ["shayan", "See you next week.", "direct", ["personal"]],
  ["bahar", "I saved the meeting notes.", "direct", ["work"]],
  ["niloofar", "ممنون، فردا بررسی می‌کنم.", "direct", ["personal"]],
  ["omid", "The numbers are ready for review.", "direct", ["work"], 1],
  ["leila", "Great, I added it to the calendar.", "direct", ["personal"], 1],
  ["navid", "Are we still meeting at four?", "direct", ["personal"], 1],
  ["roja", "پنجشنبه برای جلسه خوبه؟", "direct", ["personal"], 1],
  ["amir", "The package arrived this morning.", "direct", ["work"], 1],
  ["sara", "Could you share the latest version?", "direct", ["projects"], 1],
  ["darya", "سلام، فایل جلسه آماده‌ست.", "direct", ["personal"], 1],
  ["mina", "I can send the first draft this afternoon.", "direct", ["work", "personal"], 1],
  ["arash", "Thanks. I will check it after lunch.", "direct", ["personal"], 1],
].map(([name, preview, kind, folders, unread = 0]) => ({ name, preview, kind, folders, unread }));

const scriptSamples = [
  { name: "Sales assistant", preview: "Confirm the pickup with Ali", script: "scriptApproval", minute: 23 },
  { name: "Office assistant", preview: "The meeting moved to 15:00.", minute: 18, unread: 2 },
  { name: "Notes assistant", preview: "Find the latest planning notes", script: "scriptRequest", minute: 12, unread: 1 },
  { name: "دستیار پروژه", preview: "باز کردن پیام تحویل", script: "scriptCompleted", minute: 8 },
  { name: "Travel assistant", preview: "Update Friday’s airport pickup details", script: "scriptDeclined", minute: 3 },
].map(row => ({ kind: "agent", folders: ["work", "agents"], incoming: true, ...row }));

// Review states that the captured Android fixture does not have yet.
const previewAttention = new Map([
  ["notes_agent", { unread: 1, preview: "I collected this week's meeting notes." }],
  ["Product updates", { unread: 2 }],
  ["Research team and field notes", { unread: 4, mentioned: true }],
  ["برنامه‌ریزی تیم", { unread: 3, mentioned: true }],
]);

const query = new URLSearchParams(location.search);
const root = document.documentElement;
const phone = document.querySelector(".phone");
const timeline = document.querySelector(".timeline");
const list = document.querySelector(".rows");
const empty = document.querySelector(".empty");
const folderScroll = document.querySelector(".folder-scroll");
const startHint = document.querySelector('.folder-hint[data-edge="start"]');
const endHint = document.querySelector('.folder-hint[data-edge="end"]');
const all = document.querySelector(".all");
const nav = document.querySelector(".bottom");
const destinationPage = document.querySelector(".destination-page");
const destinationTitle = document.querySelector("#destination-title");
const destinationContent = document.querySelector(".destination-content");
const peopleSearch = document.querySelector(".people-search");
const peopleInput = peopleSearch.querySelector("input");
const leavePeople = peopleSearch.querySelector(".leave-people");
const clearPeople = peopleSearch.querySelector(".clear-people");
const peopleScope = document.querySelector(".people-scope");
const tabs = document.querySelector(".tabs");
const layoutControl = document.querySelector("#layout");
const fixtureControl = document.querySelector("#fixture");
const themeButton = document.querySelector("#theme");
const langButton = document.querySelector("#language");
const oldMenu = document.querySelector(".old-menu");
const searchButton = document.querySelector(".search");
const searchBar = document.querySelector(".search-bar");
const searchInput = searchBar.querySelector("input");
const closeSearchButton = document.querySelector(".close-search");
const createButton = document.querySelector(".create");
const createLayer = document.querySelector(".create-layer");
const createMenu = document.querySelector(".create-menu");
const createOptions = document.querySelector(".create-options");
const folders = ["work", "personal", "projects", "updates", "agents", "emptyFolder"];
const destinations = ["chats", "people", "calls", "settings"];

let lang = query.get("lang") === "fa" ? "fa" : "en";
let theme = query.get("theme") === "dark" ? "dark" : "light";
let layout = query.get("layout") === "current" ? "current" : "redesign";
let fixture = ["empty", "fresh", "scripts"].includes(query.get("list")) ? query.get("list") : "populated";
let activeDestination = "chats";
let chatScroll = 0;
let activeFolder = fixture === "empty" ? "emptyFolder" : "all";

root.classList.toggle("capture", query.has("capture"));
layoutControl.value = layout;
fixtureControl.value = fixture;

function glyph(name) {
  return `<svg class="glyph" viewBox="0 0 24 24" aria-hidden="true">${icons[name]}</svg>`;
}

function textNode(tag, className, value) {
  const node = document.createElement(tag);
  node.className = className;
  node.textContent = value;
  return node;
}

function number(value) {
  return new Intl.NumberFormat(lang).format(value);
}

function badge(value, mentioned = false) {
  const count = value > 99 ? "+" + number(99) : number(value);
  const pill = textNode("span", "badge", "");
  pill.dir = "ltr";
  if (mentioned) pill.append(textNode("span", "badge-mention", "@"));
  pill.append(count);
  return pill;
}

function clock(row) {
  const saved = row.kind === "saved";
  const minute = saved ? 4 : row.kind === "agent" ? 59 : row.unread ? 57 : 58;
  const time = new Date(2026, 11, 19, row.minute !== undefined ? 14 : saved ? 13 : 12, row.minute ?? minute);
  return new Intl.DateTimeFormat(lang, { hour: "2-digit", minute: "2-digit", hour12: false }).format(time);
}

function attention(row) {
  return (layout === "redesign" && previewAttention.get(row.name)) || row;
}

function fixtureRows() {
  if (fixture === "scripts") return scriptSamples;
  return fixture === "populated" ? samples : [];
}

function updateTab(button, key) {
  button.setAttribute("aria-current", String(activeFolder === key));
  button.replaceChildren(textNode("span", "folder-name", copy[lang][key]));
  const unread = fixtureRows()
    .filter(row => key === "all" || row.folders.includes(key))
    .map(attention)
    .filter(state => state.unread > 0);
  button.toggleAttribute("data-unread", unread.length > 0);
  if (unread.length) button.append(badge(unread.length, unread.some(state => state.mentioned)));
}

function updateFolderHints() {
  const viewport = folderScroll.getBoundingClientRect();
  let hiddenLeft = false;
  let hiddenRight = false;
  for (const folder of folderScroll.querySelectorAll("[data-unread]")) {
    const bounds = folder.getBoundingClientRect();
    hiddenLeft ||= bounds.right <= viewport.left;
    hiddenRight ||= bounds.left >= viewport.right;
    const pill = folder.querySelector(".badge");
    const pillBounds = pill.getBoundingClientRect();
    pill.classList.toggle("badge-clipped", pillBounds.left < viewport.left || pillBounds.right > viewport.right);
  }
  const rtl = phone.dir === "rtl";
  startHint.hidden = !(rtl ? hiddenRight : hiddenLeft);
  endHint.hidden = !(rtl ? hiddenLeft : hiddenRight);
}

function revealSelectedFolder() {
  const selected = folderScroll.querySelector('[aria-current="true"]');
  if (!selected) return;
  const tab = selected.getBoundingClientRect();
  const viewport = folderScroll.getBoundingClientRect();
  if (tab.left < viewport.left) {
    folderScroll.scrollBy({ left: Math.floor(tab.left - viewport.left) });
  } else if (tab.right > viewport.right) {
    folderScroll.scrollBy({ left: Math.ceil(tab.right - viewport.right) });
  }
}

function updateTabs() {
  updateTab(all, "all");
  const visible = fixture === "fresh" ? [] : fixture === "empty" || layout === "current" ? ["emptyFolder"] : folders;
  if (visible.join() !== [...folderScroll.children].map(node => node.dataset.folder).join()) {
    folderScroll.replaceChildren(...visible.map(key => {
      const button = document.createElement("button");
      button.type = "button";
      button.className = "folder";
      button.dataset.folder = key;
      return button;
    }));
  }
  for (const button of folderScroll.children) updateTab(button, button.dataset.folder);
  revealSelectedFolder();
  updateFolderHints();
}

function makeRow(row) {
  const item = document.createElement("li");
  item.className = "row";
  item.dataset.kind = row.kind;
  const { unread, mentioned, preview = row.preview } = attention(row);
  if (unread) item.dataset.unread = "";
  const grouped = row.kind === "group" || row.kind === "channel";
  const name = layout === "current" && grouped ? "" : row.name;
  const initials = name.trim().split(/\s+/).slice(0, layout === "redesign" && grouped ? 2 : 1)
    .map(word => word.slice(0, 1)).join("").toLocaleUpperCase(lang);
  const avatar = textNode("span", "avatar", initials);
  const title = textNode("div", "row-title", "");
  const agentOnAvatar = layout === "current" && row.kind === "agent";
  if (!agentOnAvatar) avatar.setAttribute("aria-hidden", "true");
  if (row.kind === "agent") {
    const mark = textNode("span", agentOnAvatar ? "agent-mark" : "row-type", "");
    mark.setAttribute("role", "img");
    mark.setAttribute("aria-label", copy[lang].agent);
    mark.innerHTML = glyph("agent");
    (agentOnAvatar ? avatar : title).append(mark);
  }
  if (grouped) title.insertAdjacentHTML("beforeend", glyph(row.kind === "channel" && layout === "current" ? "megaphone" : row.kind));
  title.append(textNode("bdi", "row-name", name), textNode("time", "row-time", clock(row)));

  const detail = textNode("div", "row-detail", "");
  if (row.kind === "agent" && !row.incoming && !unread) detail.insertAdjacentHTML("beforeend", glyph("sent"));
  const hiddenPreview = layout === "current" && (grouped || row.kind === "agent");
  if (row.script && !hiddenPreview) {
    detail.insertAdjacentHTML("beforeend", glyph("script"));
    const line = textNode("span", "row-preview", copy[lang][row.script] + " · ");
    line.append(textNode("bdi", "", preview));
    detail.append(line);
  } else {
    detail.append(textNode("bdi", "row-preview", hiddenPreview ? "" : preview));
  }
  if (unread) detail.append(badge(unread, mentioned));

  const body = textNode("div", "row-body", "");
  body.append(title, detail);
  item.append(avatar, body);
  return item;
}

function renderRows() {
  const words = copy[lang];
  const saved = { name: words.saved, preview: words.device, kind: "saved" };
  const full = [saved, ...fixtureRows()];
  const term = searchBar.hidden ? "" : searchInput.value.trim().toLocaleLowerCase(lang);
  const rows = term ? full.filter(row => `${row.name} ${attention(row).preview ?? row.preview}`.toLocaleLowerCase(lang).includes(term)) :
    full.filter(row => activeFolder === "all" || row.folders?.includes(activeFolder));
  list.replaceChildren(...rows.map(makeRow));
  empty.textContent = term ? words.noMatches : words.empty;
  empty.hidden = rows.length > 0;
}

function setFolder(folder) {
  activeFolder = folder;
  timeline.scrollTop = layout === "redesign" ? Math.min(timeline.scrollTop, phone.querySelector(".server").offsetHeight) : 0;
  updateTabs();
  renderRows();
}

function destinationCard(entries) {
  const card = textNode("ul", "destination-card", "");
  for (const [label, value] of entries) {
    const row = textNode("li", "", label);
    if (value) row.append(textNode("span", "destination-value", value));
    card.append(row);
  }
  return card;
}

function renderPeople(words) {
  const term = peopleInput.value.trim().toLocaleLowerCase(lang);
  // The fixture is in chat activity order, with Saved messages outside the account list.
  const accounts = samples.filter(row => row.kind === "direct" || row.kind === "agent");
  const recent = fixture === "fresh" ? [] : accounts;
  const inChats = recent.filter(row => row.name.toLocaleLowerCase(lang).includes(term));
  const fromDirectory = term && fixture === "fresh"
    ? accounts.filter(row => row.name.toLocaleLowerCase(lang).includes(term)) : [];

  clearPeople.hidden = !peopleInput.value;
  destinationPage.classList.toggle("destination-empty", !inChats.length && !fromDirectory.length);
  if (!inChats.length && !fromDirectory.length) {
    destinationContent.replaceChildren(textNode("p", "empty", term ? words.noMatches : words.noPeople));
    return;
  }

  const results = textNode("ul", "rows destination-contacts", "");
  for (const row of inChats) results.append(makeRow(row));
  for (const {name} of fromDirectory) {
    const row = textNode("li", "row directory-person", "");
    const body = textNode("div", "row-body", "");
    body.append(textNode("bdi", "row-name", name), textNode("bdi", "row-preview", "@" + name));
    row.append(textNode("span", "avatar", name[0].toLocaleUpperCase()), body);
    results.append(row);
  }
  destinationContent.replaceChildren(results);
}

function renderDestination() {
  const page = layout === "redesign" ? activeDestination : "chats";
  const words = copy[lang];
  timeline.hidden = page !== "chats";
  destinationPage.hidden = page === "chats";
  for (const button of nav.children) {
    if (button.dataset.page === page) button.setAttribute("aria-current", "page");
    else button.removeAttribute("aria-current");
  }
  if (page === "chats") return;
  destinationPage.dataset.page = page;
  destinationTitle.textContent = words[page];
  peopleSearch.hidden = page !== "people";
  peopleScope.hidden = page !== "people";
  peopleScope.textContent = words.accounts;
  peopleInput.placeholder = words.search;
  peopleInput.setAttribute("aria-label", words.search);
  leavePeople.setAttribute("aria-label", words.back);
  clearPeople.setAttribute("aria-label", words.clearSearch);
  destinationPage.classList.toggle("destination-empty", page === "calls");
  if (page === "people") {
    renderPeople(words);
  } else if (page === "calls") {
    destinationContent.replaceChildren(textNode("p", "empty", words.noCalls));
  } else if (page === "profile") {
    const photo = document.createElement("img");
    photo.src = "profile-photo.webp";
    photo.alt = "";
    const hero = textNode("figure", "destination-profile", "");
    hero.append(photo, textNode("figcaption", "", "@qa_chats"));
    destinationContent.replaceChildren(hero, textNode("h3", "destination-section", words.account), destinationCard([
      [words.name, "qa_chats"], [words.username, "@qa_chats"], [words.addBio], [words.addLink],
    ]));
  } else {
    destinationContent.replaceChildren(destinationCard([
      [words.language, lang === "en" ? "English" : "فارسی"], [words.appearance, words[theme]], [words.devices],
      [words.agents], [words.accounts], [words.pending],
    ]), destinationCard([[words.logout]]));
  }
}

function render() {
  const words = copy[lang];
  root.dataset.theme = theme;
  phone.dataset.layout = layout;
  phone.lang = lang;
  phone.dir = lang === "fa" ? "rtl" : "ltr";
  phone.style.setProperty("--chrome", `url("../welcome/phone/${lang}-${theme}-chrome.png")`);
  langButton.textContent = lang === "fa" ? "EN" : "FA";
  themeButton.textContent = words[theme === "light" ? "dark" : "light"];
  themeButton.lang = lang;
  oldMenu.setAttribute("aria-label", words.profile);
  startHint.setAttribute("aria-label", words.unreadBefore);
  endHint.setAttribute("aria-label", words.unreadAfter);
  searchButton.setAttribute("aria-label", words.search);
  closeSearchButton.setAttribute("aria-label", words.back);
  searchInput.placeholder = words.search;
  searchInput.setAttribute("aria-label", words.search);
  createButton.setAttribute("aria-label", words.create);
  createMenu.setAttribute("aria-label", words.create);
  createMenu.setAttribute("aria-modal", String(layout === "redesign"));
  tabs.setAttribute("aria-label", words.folders);
  nav.setAttribute("aria-label", words.main);
  list.setAttribute("aria-label", words.chats);

  const navOrder = lang === "fa" ? ["profile", ...destinations] : [...destinations, "profile"];
  nav.replaceChildren(...navOrder.map(key => {
    const button = document.createElement("button");
    button.className = "destination";
    button.type = "button";
    button.setAttribute("aria-label", words[key]);
    button.dataset.page = key;
    if (key === "profile") {
      const photo = document.createElement("img");
      photo.className = "destination-avatar";
      photo.src = "profile-photo.webp";
      photo.alt = "";
      button.append(photo);
    } else {
      button.innerHTML = glyph(key);
    }
    return button;
  }));
  createOptions.replaceChildren(...["group", "channel"].map(key => {
    const button = document.createElement("button");
    button.type = "button";
    button.setAttribute("aria-disabled", "true");
    button.tabIndex = layout === "redesign" ? 0 : -1;
    button.innerHTML = glyph(key === "channel" && layout === "current" ? "megaphone" : key);
    button.append(textNode("span", "create-label", words[key]));
    return button;
  }));
  updateTabs();
  renderRows();
  renderDestination();
  document.fonts.ready.then(updateFolderHints);
}

function showCreate(open) {
  if (open === !createLayer.hidden) return;
  createLayer.hidden = !open;
  createButton.setAttribute("aria-expanded", String(open));
  const modal = open && layout === "redesign";
  timeline.inert = modal;
  nav.inert = modal;
  if (modal) createOptions.firstElementChild.focus({ preventScroll: true });
  else if (!open) createButton.focus({ preventScroll: true });
}

function openSearch(open) {
  searchBar.hidden = !open;
  searchButton.setAttribute("aria-expanded", String(open));
  if (!open) searchInput.value = "";
  timeline.scrollTop = 0;
  renderRows();
  if (open) searchInput.focus();
  else searchButton.focus();
}

oldMenu.innerHTML = glyph("menu");
leavePeople.innerHTML = glyph("back");
clearPeople.innerHTML = glyph("close");
peopleSearch.querySelector(".people-search-mark").innerHTML = glyph("search");
createButton.innerHTML = glyph("plus");
searchButton.innerHTML = glyph("search");
closeSearchButton.innerHTML = glyph("back");
timeline.setAttribute("aria-label", "Conversations");

layoutControl.addEventListener("change", () => {
  showCreate(false);
  layout = layoutControl.value;
  activeDestination = "chats";
  timeline.scrollTop = 0;
  if (layout === "current" && activeFolder !== "emptyFolder") activeFolder = "all";
  render();
});
fixtureControl.addEventListener("change", () => {
  fixture = fixtureControl.value;
  timeline.scrollTop = 0;
  chatScroll = 0;
  setFolder(fixture === "empty" ? "emptyFolder" : "all");
  renderDestination();
});
langButton.addEventListener("click", () => { lang = lang === "en" ? "fa" : "en"; render(); });
themeButton.addEventListener("click", () => { theme = theme === "light" ? "dark" : "light"; render(); });
nav.addEventListener("click", event => {
  const button = event.target.closest("[data-page]");
  if (!button || activeDestination === button.dataset.page) return;
  if (!timeline.hidden) chatScroll = timeline.scrollTop;
  if (activeDestination === "people") peopleInput.value = "";
  if (!searchBar.hidden) openSearch(false);
  activeDestination = button.dataset.page;
  renderDestination();
  if (activeDestination === "chats") {
    timeline.scrollTop = chatScroll;
    updateFolderHints();
  } else {
    destinationPage.scrollTop = 0;
  }
});
peopleInput.addEventListener("input", () => {
  renderPeople(copy[lang]);
  destinationPage.scrollTop = 0;
});
clearPeople.addEventListener("click", () => {
  peopleInput.value = "";
  renderPeople(copy[lang]);
  destinationPage.scrollTop = 0;
  peopleInput.focus();
});
leavePeople.addEventListener("click", () => nav.querySelector('[data-page="chats"]').click());
tabs.addEventListener("click", event => {
  const button = event.target.closest("[data-folder]");
  if (button) setFolder(button.dataset.folder);
});
folderScroll.addEventListener("scroll", updateFolderHints, { passive: true });
new ResizeObserver(updateFolderHints).observe(folderScroll);
searchButton.addEventListener("click", () => openSearch(true));
closeSearchButton.addEventListener("click", () => openSearch(false));
searchInput.addEventListener("input", renderRows);
createButton.addEventListener("click", () => showCreate(createLayer.hidden));
document.addEventListener("pointerdown", event => {
  const inside = layout === "redesign" ? event.target.closest(".create-options button") : createMenu.contains(event.target);
  if (!createLayer.hidden && !inside && !createButton.contains(event.target)) showCreate(false);
});
document.addEventListener("keydown", event => {
  if (event.key === "Tab" && !createLayer.hidden && layout === "redesign") {
    const buttons = [...createOptions.children];
    const index = buttons.indexOf(document.activeElement);
    const step = event.shiftKey ? -1 : 1;
    buttons[(index + step + buttons.length) % buttons.length].focus({ preventScroll: true });
    event.preventDefault();
  }
  if (event.key !== "Escape") return;
  if (!createLayer.hidden) showCreate(false);
  else if (!searchBar.hidden) openSearch(false);
  else if (activeDestination !== "chats") {
    nav.querySelector('[data-page="chats"]').click();
    nav.querySelector('[data-page="chats"]').focus();
  }
});

render();
