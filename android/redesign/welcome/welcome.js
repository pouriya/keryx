const copy = {
  en: {
    direction: "ltr",
    light: "Light",
    dark: "Dark",
    name: "keryx",
    slogan: "Secure messaging with AI integration",
    connect: "Connect to a server",
    login: "Current Android login screen",
    position: ["Introduction, page 1 of 3", "Introduction, page 2 of 3", "Introduction, page 3 of 3"],
    encryptionTitle: "End-to-end encryption for the quantum era",
    encryptionBody: "Before sending a message, your device encrypts it in a way that only devices belonging to members of that chat can decrypt and read it.",
    openSource: "The Keryx server, agent, and clients are open source.",
    chatIntro: "Set up one or more Keryx agents and give them skills to help you in chats.",
    chatAgent: "Sales agent",
    chatYou: "You",
    chatBack: "Back to the previous introduction page",
    chatOnline: "online",
    chatToday: "Today",
    chatMessage: "Message",
    chatRequest: "Chart our daily sales this week.",
    chatFetchData: "Fetching this week’s sales from the database",
    chatActivities: "2 activities",
    chatChartTitle: "Daily sales this week",
    chatChartAlt: "Sales from Saturday to Friday were 12, 16, 13, 19, 17, 24 and 21.",
    chatReminderRequest: "Remind me in three hours to review this chart again",
    chatReminderConfirm: "Sure. I’ll remind you at 13:02.",
    chatReminder: "Time to review this week’s sales chart.",
    baselineName: "keryx",
    baseline: "An open-source, private and secure end-to-end encrypted messenger, with direct chats, groups, channels, calls and AI integration.",
  },
  fa: {
    direction: "rtl",
    light: "روشن",
    dark: "تیره",
    name: "کِریکس",
    slogan: "پیام‌رسانیِ امن با یکپارچگیِ هوش‌مصنوعی",
    connect: "اتصال به سرور",
    login: "صفحهٔ فعلی ورود در اندروید",
    position: ["معرفی، صفحهٔ ۱ از ۳", "معرفی، صفحهٔ ۲ از ۳", "معرفی، صفحهٔ ۳ از ۳"],
    encryptionTitle: "رمزنگاریِ انتهابه‌انتها برای عصر کوانتوم",
    encryptionBody: "دستگاه شما پیش از ارسال، پیام‌ها را به شکلی رمزنگاری می‌کند که فقط دستگاه‌های اعضای همان گفت‌وگو بتوانند آن‌ها را رمزگشایی کنند و بخوانند.",
    openSource: "سرور، عاملِ هوش‌مصنوعی (Agent) و برنامه‌های کِریکس (Clients) متن‌بازند.",
    chatIntro: "پس از راه‌اندازیِ یک یا چند عاملِ کِریکس (Agent) و ایجاد مهارت‌های (Skill) مورد نیازتان، آن‌ها در گفتگوها به شما کمک چشمگیری خواهند کرد.",
    chatAgent: "Sales agent",
    chatYou: "شما",
    chatBack: "بازگشت به صفحهٔ قبلی معرفی",
    chatOnline: "آنلاین",
    chatToday: "امروز",
    chatMessage: "پیام",
    chatRequest: "فروش روزانهٔ این هفته رو توی نمودار نشون بده.",
    chatFetchData: "در حال دریافت داده‌های فروش این هفته از پایگاه داده",
    chatActivities: "۲ فعالیت",
    chatChartTitle: "فروش روزانهٔ این هفته",
    chatChartAlt: "فروش از شنبه تا جمعه به‌ترتیب ۱۲، ۱۶، ۱۳، ۱۹، ۱۷، ۲۴ و ۲۱ بود.",
    chatReminderRequest: "سه ساعت دیگه یادم بنداز دوباره این نمودار رو بررسی کنم.",
    chatReminderConfirm: "حتماً. ساعت ۱۳:۰۲ بهت یادآوری می‌کنم.",
    chatReminder: "وقتشه نمودار فروش این هفته رو بررسی کنی.",
    baselineName: "کریکس",
    baseline: "یک پیام‌رسان متن‌باز، خصوصی و امن، با رمزنگاری انتهابه‌انتها، با گفتگوی دونفره، گروه، کانال، تماس و یکپارچگی با هوش مصنوعی.",
  },
};

const numbers = { en: new Intl.NumberFormat("en-US"), fa: new Intl.NumberFormat("fa-IR") };
const previewLabels = ["Opening page", "Encryption and security", "AI chat"];

const parameters = new URLSearchParams(location.search);
const template = document.querySelector("#phone-template");
const encryptionTemplate = document.querySelector("#encryption-template");
const chatTemplate = document.querySelector("#chat-template");
const sizeButtons = document.querySelectorAll("[data-preview-size]");
const sizeControl = document.querySelector("#chat-size-control");
const previewLabel = document.querySelector("#opening-label");
const phoneReference = document.querySelector("#phone-reference");
const capture = parameters.get("capture");
const desktopCapture = capture === "desktop-chat";
const compareInstalled = capture === null && parameters.get("compare") === "1";
const captureLayout = capture === "baseline" ? "baseline" : "opening";
let language = parameters.get("lang") === "fa" ? "fa" : "en";
let theme = parameters.get("theme") === "dark" ? "dark" : "light";
let size = parameters.get("size") === "desktop" ? "desktop" : "mobile";
const requestedPage = Number(parameters.get("page"));
let page = Number.isInteger(requestedPage) && requestedPage >= 1 && requestedPage <= previewLabels.length
  ? requestedPage : 1;
if (desktopCapture) page = 3;
document.documentElement.classList.toggle("capture", capture !== null);
document.documentElement.classList.toggle("desktop-chat", desktopCapture);
document.documentElement.classList.toggle("compare-installed", compareInstalled);

const previews = Array.from(document.querySelectorAll(".preview"), (section) => {
  const layout = section.dataset.layout;
  section.append(template.content.cloneNode(true));
  const phone = section.querySelector(".phone");
  const welcome = phone.querySelector(".welcome");
  const media = welcome.querySelector(".welcome-hero");
  const copyZone = welcome.querySelector(".welcome-copy");
  const caption = copyZone.querySelector(".caption-content");
  const navigation = phone.querySelector(".language");
  const controls = phone.querySelector(".welcome-controls");
  const themeToggle = controls.querySelector(".switch-theme");
  const languageToggle = controls.querySelector(".switch-language");
  const connect = phone.querySelector(".connect");
  const login = phone.querySelector(".login-reference");
  const back = section.querySelector(".back");
  const buttons = navigation.querySelectorAll("[data-language]");
  const brand = welcome.querySelector(".brand");
  const openingCopy = welcome.querySelector(".opening-copy");
  const openingMark = welcome.querySelector(".opening-mark");
  const description = welcome.querySelector(".description");
  const position = phone.querySelector(".page-position");
  const dots = position.querySelectorAll("[data-page-target]");
  let fitPage;
  phone.dataset.layout = layout;
  phone.dataset.font = layout === "baseline" ? "phone" : "vazir";
  section.hidden = capture !== null ? layout !== captureLayout : layout === "baseline" && !compareInstalled;

  if (layout === "baseline") {
    brand.querySelector(".brand-name").dataset.copy = "baselineName";
    description.dataset.copy = "baseline";
    position.remove();
  } else {
    const encryption = encryptionTemplate.content.cloneNode(true);
    const chat = chatTemplate.content.cloneNode(true);
    media.append(encryption.querySelector(".encryption-art"), chat.querySelector(".ai-chat"));
    caption.append(encryption, chat);
    brand.querySelector(".mark").remove();
    media.hidden = controls.hidden = false;
    navigation.remove();
    themeToggle.addEventListener("click", () => {
      theme = theme === "light" ? "dark" : "light";
      render();
    });
    languageToggle.addEventListener("click", () => {
      language = language === "en" ? "fa" : "en";
      render();
    });
    const chatPreview = media.querySelector(".ai-chat");
    const illustrations = [openingMark, media.querySelector(".encryption-art"), chatPreview];
    fitPage = () => {
      if (document.documentElement.classList.contains("desktop-preview")) return;
      const style = getComputedStyle(welcome);
      const width = welcome.clientWidth - parseFloat(style.paddingLeft) - parseFloat(style.paddingRight);
      caption.style.setProperty("--copy-width", `${width}px`);
      if (!chatPreview.hidden) {
        const chatHeight = media.clientHeight - 2 * Math.min(12, media.clientHeight * 0.08);
        const zoom = Math.min(0.63, chatHeight / chatPreview.offsetHeight, media.clientWidth / chatPreview.offsetWidth);
        media.style.setProperty("--chat-zoom", Math.max(0.01, zoom));
      }
      const artwork = illustrations[page - 1];
      const image = artwork.getBoundingClientRect();
      const pane = welcome.getBoundingClientRect();
      let artBottom = image.bottom;
      if (page <= 2) {
        const artworkStyle = getComputedStyle(artwork);
        const center = -parseFloat(artworkStyle.getPropertyValue("--art-center-y")) / 100;
        const visibleHeight = parseFloat(artworkStyle.getPropertyValue("--art-visible-height"));
        artBottom = image.top + image.height * (center + visibleHeight / 2);
      }
      const copyGap = Math.max(0, pane.bottom - artBottom);
      const copyLimit = copyGap - Math.min(8, copyGap * 0.2);
      copyZone.style.setProperty("--copy-start", `${artBottom - pane.top}px`);
      caption.style.setProperty("--copy-zoom", Math.max(0.01, Math.min(1, copyLimit / Math.max(1, caption.offsetHeight))));
    };
    const fit = new ResizeObserver(fitPage);
    fit.observe(welcome);
    fit.observe(caption);
    fit.observe(media);
    const chatBack = welcome.querySelector(".chat-back");
    chatBack.disabled = desktopCapture;
    chatBack.addEventListener("click", () => {
      goToPage(2);
      dots[1].focus({ preventScroll: true });
    });

    for (const dot of dots) {
      dot.addEventListener("click", () => goToPage(Number(dot.dataset.pageTarget)));
    }

    let start;
    welcome.addEventListener("pointerdown", (event) => {
      if (desktopCapture || !event.isPrimary || event.button !== 0 || event.target.closest("button")) return;
      start = { id: event.pointerId, x: event.clientX, y: event.clientY };
    });
    welcome.addEventListener("pointermove", (event) => {
      if (!start || event.pointerId !== start.id) return;
      const dx = event.clientX - start.x;
      const dy = event.clientY - start.y;
      if (!position.hasAttribute("data-dragging")) {
        if (Math.abs(dx) < 8 || Math.abs(dx) <= Math.abs(dy)) return;
        welcome.setPointerCapture(event.pointerId);
        position.setAttribute("data-dragging", "");
      }
      const distance = (phone.dir === "rtl" ? dx : -dx) / welcome.clientWidth;
      const previewPage = Math.max(1, Math.min(previewLabels.length, page + distance));
      position.style.setProperty("--indicator-offset", `${(previewPage - 2) * 28}px`);
    });
    function finishSwipe() {
      start = null;
      position.removeAttribute("data-dragging");
      position.style.setProperty("--indicator-offset", `${(page - 2) * 28}px`);
    }
    welcome.addEventListener("pointercancel", finishSwipe);
    welcome.addEventListener("pointerup", (event) => {
      if (!start || event.pointerId !== start.id) return;
      const dx = event.clientX - start.x;
      const dy = event.clientY - start.y;
      finishSwipe();
      if (Math.abs(dx) < 48 || Math.abs(dx) <= Math.abs(dy)) return;
      const forward = (dx < 0) === (phone.dir === "ltr");
      if (event.pointerType === "mouse") window.getSelection()?.removeAllRanges();
      goToPage(page + (forward ? 1 : -1));
    });
  }

  for (const button of buttons) {
    button.addEventListener("click", () => {
      language = button.dataset.language;
      render();
    });
  }

  function showLogin(show) {
    login.hidden = !show;
    navigation.inert = show;
    controls.inert = show;
    welcome.inert = show;
    position.inert = show;
    connect.inert = show;
    back.hidden = !show;
    if (layout === "baseline") phoneReference.hidden = show;
    render();
    (show ? back : connect).focus();
  }

  connect.addEventListener("click", () => {
    if (layout === "baseline") {
      showLogin(true);
    } else {
      const loginQuery = new URLSearchParams({ lang: language, theme });
      location.assign(`../login/index.html?${loginQuery}`);
    }
  });
  back.addEventListener("click", () => showLogin(false));
  const chat = welcome.querySelector(".ai-chat");
  return {
    phone,
    buttons,
    login,
    openingCopy,
    openingMark,
    themeToggle,
    languageToggle,
    encryption: welcome.querySelector(".encryption"),
    encryptionArt: welcome.querySelector(".encryption-art"),
    chat,
    chatIntro: welcome.querySelector(".chat-intro"),
    chart: chat?.querySelector(".sales-chart"),
    chatBack: chat?.querySelector(".chat-back"),
    times: chat?.querySelectorAll("time"),
    position: layout === "opening" ? position : null,
    dots,
    fitPage,
    fields: phone.querySelectorAll("[data-copy]"),
  };
});

function goToPage(next) {
  if (next < 1 || next > previewLabels.length || next === page) return;
  page = next;
  render();
}

function renderIntro(element, text) {
  const parts = text.split(/\b(Agent|Skill|agents|skills)\b/);
  element.replaceChildren(...parts.map((part, index) => {
    if (index % 2 === 0) return part;
    const term = document.createElement("strong");
    term.textContent = part;
    return term;
  }));
}

function render() {
  const words = copy[language];
  const variant = `${language}-${theme}`;
  const pageIndex = page - 1;
  previewLabel.textContent = previewLabels[pageIndex];
  document.documentElement.dataset.theme = theme;
  document.documentElement.classList.toggle("desktop-preview", desktopCapture || (page === 3 && size === "desktop"));
  sizeControl.hidden = page !== 3;
  for (const button of sizeButtons) {
    button.setAttribute("aria-pressed", String(button.dataset.previewSize === size));
  }
  phoneReference.href = `phone/${variant}.png`;
  for (const {
    phone, buttons, login, openingCopy, openingMark, themeToggle, languageToggle,
    encryption, encryptionArt, chat, chatIntro, chart, chatBack, times, position, dots, fitPage, fields,
  } of previews) {
    phone.lang = language;
    phone.dir = words.direction;
    if (chat) {
      phone.dataset.page = page;
      themeToggle.textContent = words[theme === "light" ? "dark" : "light"];
      languageToggle.textContent = language === "en" ? "FA" : "EN";
      languageToggle.setAttribute("aria-label", language === "en" ? "Persian" : "English");
      openingCopy.hidden = openingMark.hidden = pageIndex !== 0;
      openingMark.src = `../../../assets/wing-${theme === "dark" ? "white" : "navy"}-1024.png`;
      encryption.hidden = encryptionArt.hidden = pageIndex !== 1;
      chat.hidden = chatIntro.hidden = pageIndex !== 2;
      chat.dir = words.direction;
      position.setAttribute("aria-label", words.position[pageIndex]);
      position.style.setProperty("--indicator-offset", `${(page - 2) * 28}px`);
      for (const [index, dot] of dots.entries()) {
        const current = index === pageIndex;
        dot.setAttribute("aria-current", current ? "page" : "false");
        dot.setAttribute("aria-label", words.position[index]);
      }
      for (const time of times) {
        time.textContent = time.dateTime.replace(/\d/g, (digit) => numbers[language].format(digit));
      }
      chart.src = `ai-chat/sales-${variant}.png`;
      chart.alt = words.chatChartAlt;
      chatBack.setAttribute("aria-label", words.chatBack);
    }
    for (const element of fields) {
      const text = words[element.dataset.copy];
      if (element === chatIntro) renderIntro(element, text);
      else element.textContent = text;
    }
    for (const button of buttons) {
      button.setAttribute("aria-pressed", String(button.dataset.language === language));
    }
    if (!login.hidden) {
      login.src = `../reference/phone/login-${variant}.png`;
      login.alt = words.login;
    }
    if (fitPage) requestAnimationFrame(fitPage);
  }
}

for (const button of sizeButtons) {
  button.addEventListener("click", () => {
    size = button.dataset.previewSize;
    render();
  });
}
render();
