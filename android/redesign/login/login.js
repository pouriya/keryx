const copy = {
  en: {
    direction: "ltr",
    light: "Light",
    dark: "Dark",
    login: "Log in",
    signup: "Sign up",
    address: "Server link",
    username: "Username",
    password: "Password",
    captchaCode: "Code in the picture",
    captchaImage: "CAPTCHA",
    refreshCaptcha: "New CAPTCHA",
    registrationClosed: "This server does not allow registration.",
    showPassword: "Show password",
    hidePassword: "Hide password",
    needAddress: "This needs a server link, like https://chat.example.com.",
    needUsername: "You should set a username.",
    needPassword: "You should set a password.",
    needCaptcha: "You should set the code.",
  },
  fa: {
    direction: "rtl",
    light: "روشن",
    dark: "تیره",
    login: "ورود",
    signup: "ثبت‌نام",
    address: "لینک سرور",
    username: "نام کاربری",
    password: "رمز عبور",
    captchaCode: "کد تصویر",
    captchaImage: "تصویر کپچا",
    refreshCaptcha: "کپچای تازه",
    registrationClosed: "ثبت نام در این سرور مجاز نیست",
    showPassword: "نمایش رمز عبور",
    hidePassword: "پنهان کردن رمز عبور",
    needAddress: "این یک لینک سرور می‌خواهد، مثل https://chat.example.com.",
    needUsername: "باید یک نام کاربری بگذاری.",
    needPassword: "باید یک رمز عبور بگذاری.",
    needCaptcha: "باید کد را بگذاری.",
  },
};

const query = new URLSearchParams(location.search);
const root = document.documentElement;
const phone = document.querySelector(".phone");
const form = document.querySelector(".setup");
const serverState = document.querySelector("#server-state");
const themeButton = document.querySelector("#theme");
const languageButton = document.querySelector("#language");
const heading = document.querySelector(".setup-title");
const primary = document.querySelector(".primary");
const quiet = document.querySelector(".quiet");
const eye = document.querySelector(".password-toggle");
const captchaRow = document.querySelector(".captcha-row");
const captchaPicture = captchaRow.querySelector("img");
const refreshCaptcha = document.querySelector(".captcha-refresh");
const formError = document.querySelector(".form-error");
const fields = Object.fromEntries([...form.querySelectorAll("[data-field]")].map((row) => [row.dataset.field, {
  row,
  label: row.querySelector("label"),
  input: row.querySelector("input"),
  error: row.querySelector(".field-error"),
}]));

let language = query.get("lang") === "fa" ? "fa" : "en";
let theme = query.get("theme") === "dark" ? "dark" : "light";
serverState.value = ["captcha", "closed"].includes(query.get("server")) ? query.get("server") : "standard";
let view = query.get("view") === "signup" && serverState.value !== "closed" ? "signup" : "login";
let captchaSample = 1;

root.classList.toggle("capture", query.has("capture"));
phone.dataset.font = query.get("font") === "phone" ? "phone" : "vazir";

function render() {
  const words = copy[language];
  const variant = `${language}-${theme}`;
  root.dataset.theme = theme;
  phone.lang = language;
  phone.dir = words.direction;
  phone.style.setProperty("--chrome", `url("../welcome/phone/${variant}-chrome.png")`);
  themeButton.textContent = words[theme === "dark" ? "light" : "dark"];
  themeButton.lang = language;
  languageButton.textContent = language === "en" ? "FA" : "EN";
  heading.textContent = words[view];
  primary.textContent = words[view];
  quiet.textContent = words[view === "login" ? "signup" : "login"];
  quiet.classList.toggle("outlined", view === "login");
  const captchaRequired = serverState.value === "captcha";
  captchaRow.hidden = fields.captcha.row.hidden = !captchaRequired;
  if (captchaRequired) {
    captchaPicture.src = `captcha/sample-${captchaSample}.png`;
    captchaPicture.alt = words.captchaImage;
    refreshCaptcha.setAttribute("aria-label", words.refreshCaptcha);
  }
  formError.textContent = formError.hidden ? "" : words.registrationClosed;
  const shown = fields.password.input.type === "text";
  eye.setAttribute("aria-label", words[shown ? "hidePassword" : "showPassword"]);
  eye.setAttribute("aria-pressed", String(shown));
  eye.querySelector(".eye-slash").hidden = !shown;
  for (const { label, input, error } of Object.values(fields)) {
    const caption = words[label.dataset.copy];
    label.textContent = caption;
    input.placeholder = caption;
    if (error.dataset.key) error.textContent = words[error.dataset.key];
  }
}

function setError(field, key) {
  field.row.toggleAttribute("data-invalid", Boolean(key));
  field.error.hidden = !key;
  if (key) {
    field.error.dataset.key = key;
    field.error.textContent = copy[language][key];
    field.input.setAttribute("aria-invalid", "true");
    field.input.setAttribute("aria-describedby", field.error.id);
  } else {
    delete field.error.dataset.key;
    field.input.removeAttribute("aria-invalid");
    field.input.removeAttribute("aria-describedby");
  }
}

themeButton.addEventListener("click", () => {
  theme = theme === "light" ? "dark" : "light";
  render();
});
languageButton.addEventListener("click", () => {
  language = language === "en" ? "fa" : "en";
  render();
});
serverState.addEventListener("change", () => {
  if (serverState.value === "closed") view = "login";
  formError.hidden = true;
  fields.captcha.input.value = "";
  for (const field of Object.values(fields)) setError(field);
  render();
});
quiet.addEventListener("click", () => {
  if (view === "login" && serverState.value === "closed") {
    formError.hidden = false;
    render();
    return;
  }
  view = view === "login" ? "signup" : "login";
  for (const field of Object.values(fields)) setError(field);
  render();
});
refreshCaptcha.addEventListener("click", () => {
  captchaSample = captchaSample === 1 ? 2 : 1;
  fields.captcha.input.value = "";
  setError(fields.captcha);
  render();
});
eye.addEventListener("click", () => {
  fields.password.input.type = fields.password.input.type === "password" ? "text" : "password";
  render();
});

for (const field of Object.values(fields)) {
  field.input.addEventListener("input", () => {
    setError(field);
    formError.hidden = true;
  });
}

form.addEventListener("submit", (event) => {
  event.preventDefault();
  formError.hidden = true;
  const inputOrder = [["address", "needAddress"], ["username", "needUsername"], ["password", "needPassword"]];
  if (serverState.value === "captcha") inputOrder.push(["captcha", "needCaptcha"]);
  for (const [name, error] of inputOrder) {
    const field = fields[name];
    const empty = name === "password" ? !field.input.value : !field.input.value.trim();
    if (empty || (name === "address" && field.input.validity.typeMismatch)) {
      setError(field, error);
      field.input.focus();
      break;
    }
  }
});

render();
