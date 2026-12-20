const one = (selector) => document.querySelector(selector);
const phone = one('.phone');
const timeline = one('.timeline');
const messages = one('#messages');
const modal = one('#times');
const native = one('#native');
const capturePath = '../reference/chat-qa/';
const switches = new URLSearchParams(location.search);
let layout = switches.get('layout') === 'current' ? 'current' : 'redesign';
let language = switches.get('lang') === 'fa' ? 'fa' : 'en';
let theme = switches.get('theme') === 'light' ? 'light' : 'dark';
let fixture = ['media', 'stress'].includes(switches.get('fixture')) ? switches.get('fixture') : 'text';
let activeStamp;
let activeRow;
let nativeState = 'chat';

const labels = {
  en: { day: 'Today', message: 'Message', times: 'Message times', close: 'Close', answer: 'Answer', pending: 'Not yet', saved: 'Server saved', received: 'Received', seen: 'Seen' },
  fa: { day: 'امروز', message: 'پیام', times: 'زمان‌های پیام', close: 'بستن', answer: 'پاسخ', pending: 'هنوز نه', saved: 'ذخیره در سرور', received: 'دریافت شد', seen: 'دیده شد' },
};

// The current Android wrapping and bubble dimensions at the Galaxy A54's layout width.
// Dimensions are recorded in the 270px reference coordinate space.
const url = 'https://example.com/report?id=2468';
const textRows = [
  { lines: ['Can you check this?'], en: [130, 23.8, 3.5], fa: [130, 24.2, 3.5], times: ['14:46:33', '14:46:33', '14:47:35'] },
  { lines: ['لینک گزارش', `${url} و شماره`, '۱۲۳۴۵۶ است.'], rtl: true, en: [210, 52.9, 2.2], fa: [211, 52.3, 2.2], times: ['14:46:33', '14:46:34', '14:47:35'] },
  { lines: ['OK'], mine: true, en: [73, 24, 2.9], fa: [73, 23.9, 3.8], times: ['14:46:44', '14:46:46'] },
  { lines: ['شماره سفارش 24816', 'است.'], faLines: ['شماره سفارش 24816 است.'], rtl: true, mine: true, en: [112, 39.8, 2.1], fa: [157, 26.8, 2.1], times: ['14:46:44', '14:46:46'] },
  { lines: ['Please review گزارش فروش with order 24816', 'before 15:30.'], mine: true, en: [211, 40.3, 2.1], fa: [211, 40, 2.2], times: ['14:46:44', '14:46:46'] },
  { lines: ['رسید،', 'ممنون.'], faLines: ['رسید، ممنون.'], rtl: true, en: [67, 40.1, 2.7], fa: [88, 27.1, 3], times: ['14:46:46', '14:46:46', '14:47:35'] },
  { lines: [url], mine: true, en: [177, 40.6, 3.4], fa: [177, 40.6, 3.4], times: ['14:46:46', '14:46:46'] },
  { lines: ['۱۲۳۴۵۶'], mine: true, en: [81, 26.5, 2.4], fa: [81, 26.5, 2.4], times: ['14:46:50'] },
];
const seenExample = { ...textRows[2], times: [...textRows[2].times, '14:52:04'] };
const queuedRows = [
  { lines: ['Queued example 45678'], mine: true, en: [161, 24.1, 2.5], times: ['14:57:00'] },
  { lines: ['Waiting offline 45679'], mine: true, queued: true, en: [151, 24.1, 2.2], times: ['14:59:00'] },
];
const mediaRows = [
  { lines: ['نسخه 2.4 آماده است — ticket 23680, also ۴۵۶۷۸.'], rtl: true, kind: 'reaction', en: [211, 67, 3.5], fa: [204, 67, 3.5], times: ['14:50:06', '14:50:06', '14:52:28'] },
  { kind: 'sticker', lines: [''], en: [109, 111, 3.5], fa: [109, 111, 3.5], times: ['14:50:07', '14:50:07', '14:52:28'] },
  { kind: 'question', lines: ['A few questions about lunch'], en: [211, 86, 2.5], fa: [211, 86, 2.5], times: ['14:50:08', '14:50:08', '14:52:28'] },
  { kind: 'graph', lines: ['Weekly sales · فروش هفتگی'], en: [211, 194, 2], fa: [211, 194, 2], times: ['14:50:09', '14:50:09', '14:52:28'] },
];
const stressRows = [
  { lines: ['👍'], times: ['09:05:00', '09:05:04'] },
  { lines: ['OK'], mine: true, times: ['09:05:05', '09:05:06', '09:06:00'] },
  { lines: ['12345 / ۱۲۳۴۵'], times: ['09:07:00', '09:07:05'] },
  { lines: ['(نسخه 2.4.1) آماده است؟ کد ۱۲۳۴۵۶ را بررسی کن.'], mine: true, times: ['09:08:00', '09:08:05'] },
  { lines: ['Please check «گزارش فروش» (order 24816) before 15:30.'], times: ['09:09:00', '09:09:05'] },
  { lines: ['لینک گزارش (https://example.com/report?id=2468&view=weekly)، اینجاست.'], times: ['09:10:00', '09:10:05'] },
  { lines: ['ساعت ۱۴:۰۵، مبلغ −۱۲٬۳۴۵٫۶۰ ریال و شمارهٔ +98 (912) 123 4567.'], mine: true, times: ['09:11:00'] },
  { lines: ['این دو بند جدا هستند:', '', 'English after a blank line (SKU-24816).', 'پیوند (https://example.com/docs/plan_(2026)) همین است.'], mine: true, times: ['09:12:00', '09:12:05', '09:13:00'] },
  { lines: ['https://example.com/reports/weekly-sales?order=24816&region=tehran&range=2026-12-01_to_2026-12-20&format=spreadsheet&include_archived=true'], mine: true, times: ['09:14:00'] },
];

const isRedesign = () => layout === 'redesign';

function element(tag, className, value) {
  const node = document.createElement(tag);
  if (className) node.className = className;
  if (value) node.textContent = value;
  return node;
}

function icon(path, width, height = width, view = '0 0 24 24', stroke = 2) {
  return `<svg width="${width}" height="${height}" viewBox="${view}" fill="none" stroke="currentColor" stroke-width="${stroke}" stroke-linejoin="round" stroke-linecap="round" aria-hidden="true">${path}</svg>`;
}

one('.nav-back').innerHTML = icon('<path d="M11.5 5.5 5 12l6.5 6.5M5 12h14"/>', 26, 26, '0 0 24 24', 2.2);
one('.attach').innerHTML = icon('<path d="M8 13.5l6-6a2.2 2.2 0 0 1 3.1 3.1l-7.3 7.3a3.7 3.7 0 0 1-5.2-5.2l8.3-8.3a5 5 0 0 1 7.1 7.1l-8 8"/>', 21);
one('.stickers').innerHTML = icon('<circle cx="12" cy="12" r="9"/><path d="M8.5 14.5q3.5 4 7 0"/><circle cx="9" cy="9.5" r="1.2" fill="currentColor" stroke="none"/><circle cx="15" cy="9.5" r="1.2" fill="currentColor" stroke="none"/>', 24);
one('.mic').innerHTML = icon('<path d="M9 6a3 3 0 0 1 6 0v6a3 3 0 0 1-6 0zm-3 5v1a6 6 0 0 0 12 0v-1m-6 7v3m-3 0h6"/>', 20);

function appendText(line, text) {
  // Match Android's link/number span priority, including Western and Persian digits.
  const spans = /https?:\/\/[^\s]+|[\p{Nd}]{5,}/giu;
  let offset = 0;
  for (const match of text.matchAll(spans)) {
    line.append(text.slice(offset, match.index));
    const value = match[0];
    if (/^https?:/i.test(value)) {
      line.append(messageLink(value));
    } else {
      line.append(copyableNumber(value));
    }
    offset = match.index + value.length;
  }
  line.append(text.slice(offset));
}

function messageLink(value) {
  const link = element('a', '', value);
  link.href = value;
  link.target = '_blank';
  link.rel = 'noopener noreferrer';
  return link;
}

function copyableNumber(value) {
  const copy = element('span', 'copy', value);
  copy.tabIndex = 0;
  copy.setAttribute('role', 'button');
  const copyValue = async () => {
    try {
      await navigator.clipboard.writeText(value);
    } catch {
      const range = document.createRange();
      range.selectNodeContents(copy);
      getSelection().removeAllRanges();
      getSelection().addRange(range);
    }
  };
  copy.addEventListener('click', copyValue);
  copy.addEventListener('keydown', (event) => {
    if (event.key === 'Enter' || event.key === ' ') {
      event.preventDefault();
      copyValue();
    }
  });
  return copy;
}

function linkLength(value) {
  let end = value.length;
  const closing = { ')': '(', ']': '[', '}': '{' };
  while (end > 0) {
    const tail = value[end - 1];
    if (/[.,!?;:،؛؟…»”’]/u.test(tail)) {
      end--;
      continue;
    }
    if (closing[tail]) {
      const body = value.slice(0, end);
      if (body.split(tail).length > body.split(closing[tail]).length) {
        end--;
        continue;
      }
    }
    break;
  }
  return end;
}

function appendBidirectionalText(line, text) {
  // Whole number expressions and URLs stay in reading order within the surrounding paragraph.
  const tokens = /https?:\/\/[^\s<>«»“”]+|\+\p{Nd}{1,3}(?:[ \u00a0]\(?\p{Nd}{2,4}\)?){2,4}(?!\p{Nd})|[+−-]?\p{Nd}+(?:[.,:/٬٫–-]\p{Nd}+)*(?:[%٪])?/giu;
  let offset = 0;
  for (const match of text.matchAll(tokens)) {
    line.append(text.slice(offset, match.index));
    const value = match[0];
    if (/^https?:/i.test(value)) {
      const end = linkLength(value);
      const address = value.slice(0, end);
      if (URL.canParse(address)) {
        const link = messageLink(address);
        link.dir = 'ltr';
        line.append(link, value.slice(end));
      } else {
        line.append(value);
      }
    } else {
      const number = element('bdi', 'number');
      number.dir = 'ltr';
      // Copy the original digits and separators without changing their script.
      number.append((value.match(/\p{Nd}/gu) || []).length >= 5 ? copyableNumber(value) : value);
      line.append(number);
    }
    offset = match.index + value.length;
  }
  line.append(text.slice(offset));
  // Isolated runs are deliberately ignored by dir=auto. URL- and number-only lines use LTR.
  if (!Array.from(line.childNodes).some((node) => node.nodeType === Node.TEXT_NODE && /\p{L}/u.test(node.textContent))) {
    line.dir = 'ltr';
  }
}

function timestamp(row, current, bubble) {
  const meta = element('div', 'meta');
  if (isRedesign()) meta.dir = 'ltr';
  const short = row.times[0].slice(0, 5);
  const stamp = element('button', '', short);
  stamp.type = 'button';
  stamp.disabled = Boolean(row.queued);
  stamp.setAttribute('aria-label', `${current.times} · ${short}`);
  stamp.addEventListener('click', () => {
    if (row === textRows[2] || row === seenExample) setCapture('times');
    showTimes(row, stamp);
  });
  meta.append(stamp);
  if (row.mine) {
    const mark = element('span', row.times[2] ? 'mark seen' : 'mark');
    mark.setAttribute('role', 'img');
    mark.setAttribute('aria-label', row.queued ? 'Waiting to send' : row.times[2] ? current.seen : row.times[1] ? current.received : current.saved);
    mark.innerHTML = row.queued
      ? icon('<circle cx="12" cy="12" r="8.16"/><path d="M12 7.7V12l2.9 1.9"/>', 18, 18, '0 0 24 24', 2.65)
      : row.times[1]
      ? icon('<path d="m18 6-11 11-5-5m23.5-5.5-11 11-1.5-1.5"/>', 20, 16, '0 0 30 24')
      : icon('<path d="m20 6-11 11-5-5"/>', 16);
    meta.append(mark);
  }
  bubble.append(meta);
}

function addChart(bubble) {
  const chart = element('div', 'chart');
  chart.setAttribute('role', 'img');
  chart.setAttribute('aria-label', 'Weekly sales chart. Monday 12, Tuesday 18, Wednesday 15.');
  chart.innerHTML = `<svg viewBox="0 0 280 187" aria-hidden="true" direction="ltr" xmlns="http://www.w3.org/2000/svg">
    <path d="M35 19H267M35 47H267M35 75H267M35 103H267M35 130H267" fill="none" stroke="var(--grid)" />
    <path d="M35 19v111h232" fill="none" stroke="var(--axis)" />
    <g fill="var(--bar)"><path d="M54 63h39v67H54zm77-34h39v101h-39zm77 17h39v84h-39z"/><path d="M37 158h6v6h-6z"/></g>
    <g fill="var(--chart-ink)" font-family="Roboto, sans-serif" font-size="7">
      <text x="26" y="22" text-anchor="end">20</text><text x="26" y="49" text-anchor="end">15</text>
      <text x="26" y="77" text-anchor="end">10</text><text x="26" y="105" text-anchor="end">5</text><text x="26" y="132" text-anchor="end">0</text>
      <text x="74" y="60" text-anchor="middle">12</text><text x="151" y="26" text-anchor="middle">18</text><text x="228" y="43" text-anchor="middle">15</text>
      <text x="74" y="141" text-anchor="middle">Mon</text><text x="151" y="141" text-anchor="middle">Tue</text><text x="228" y="141" text-anchor="middle">Wed</text>
      <text x="48" y="164">Sales</text>
    </g></svg>`;
  const title = element('div', 'graph-title', 'Weekly sales');
  if (isRedesign()) title.dir = 'ltr';
  bubble.append(title, chart);
}

function renderRow(row, current) {
  const redesign = isRedesign();
  const bubble = element('article', ['bubble', row.mine && 'mine', row.kind].filter(Boolean).join(' '));
  if (!redesign) {
    const [width, height, gap] = row[language];
    bubble.style.setProperty('--width', `${width * 64 / 45}px`);
    bubble.style.setProperty('--height', `${height * 64 / 45}px`);
    bubble.style.setProperty('--gap', `${gap * 64 / 45}px`);
  }
  if (!row.kind || row.kind === 'reaction') {
    const copy = element('div', 'message-copy');
    copy.dir = language === 'fa' || row.rtl ? 'rtl' : 'ltr';
    const lines = redesign ? (fixture === 'stress' ? row.lines : [row.lines.join(' ')]) : (language === 'fa' && row.faLines) || row.lines;
    for (const text of lines) {
      const line = element('span', 'message-line');
      if (redesign) {
        line.dir = 'auto';
        if (text) appendBidirectionalText(line, text);
        else line.append(document.createElement('br'));
      } else {
        if (language === 'en' && text.startsWith(`${url} `)) line.dir = 'ltr';
        appendText(line, text);
      }
      copy.append(line);
    }
    bubble.append(copy);
  } else if (row.kind === 'sticker') {
    const sticker = element('img', 'bot-sticker');
    sticker.src = '../../../server/src/stickers/bit-today.webp';
    sticker.alt = 'Robot sticker';
    bubble.append(sticker);
  } else if (row.kind === 'question') {
    const title = element('strong', 'question-title', row.lines[0]);
    const prompt = element('div', 'question-prompt', 'Where should we eat?');
    if (redesign) title.dir = prompt.dir = 'auto';
    bubble.append(title, prompt, element('span', 'answer', current.answer));
  } else if (row.kind === 'graph') {
    addChart(bubble);
    const caption = element('div', 'graph-caption', row.lines[0]);
    if (redesign) caption.dir = 'auto';
    bubble.append(caption);
  }
  if (redesign) {
    const footer = element('footer', 'bubble-footer');
    footer.dir = 'ltr';
    if (row.kind === 'reaction') footer.append(element('span', 'reaction-chip', '👍'));
    timestamp(row, current, footer);
    bubble.append(footer);
  } else {
    if (row.kind === 'reaction') bubble.append(element('span', 'reaction-chip', '👍'));
    timestamp(row, current, bubble);
  }
  return bubble;
}

function showTimes(row, stamp) {
  const current = labels[language];
  activeStamp = stamp;
  activeRow = row;
  one('#times-title').textContent = current.times;
  const quote = one('#quote');
  const text = row.lines.join(fixture === 'stress' ? '\n' : ' ').trim() || 'Sticker';
  quote.replaceChildren();
  if (isRedesign()) {
    for (const paragraph of text.split('\n')) {
      const line = element('span', 'message-line');
      line.dir = 'auto';
      if (paragraph) appendBidirectionalText(line, paragraph);
      else line.append(document.createElement('br'));
      quote.append(line);
    }
  } else {
    quote.textContent = text;
  }
  one('#close').textContent = current.close;
  one('#time-rows').replaceChildren(...['saved', 'received', 'seen'].map((key, index) => {
    const line = element('div');
    const value = row.times[index];
    const detail = element('dd', value ? '' : 'muted', value || current.pending);
    if (value) detail.dir = 'ltr';
    line.append(element('dt', '', current[key]), detail);
    return line;
  }));
  if (!modal.open) modal.show();
  one('.times-panel').focus({ preventScroll: true });
}

function setCapture(state) {
  nativeState = state;
  const prefix = fixture === 'media' ? 'media-' : '';
  const suffix = fixture === 'text' && state !== 'chat' ? `-${state}` : '';
  native.src = `${capturePath}${prefix}${language}-${theme}${suffix}.png`;
  native.alt = state === 'times' ? 'Message times on the Galaxy A54' : 'Chat on the Galaxy A54';
  for (const button of document.querySelectorAll('[data-capture]')) {
    button.setAttribute('aria-pressed', String(button.dataset.capture === nativeState));
  }
}

function render() {
  const current = labels[language];
  const redesign = isRedesign();
  const media = fixture === 'media';
  const stress = fixture === 'stress';
  const marksAvailable = !media && !stress && theme === 'dark';
  const clockAvailable = marksAvailable && language === 'en';
  const seen = marksAvailable && nativeState === 'seen';
  const clock = clockAvailable && nativeState === 'clock';
  let rows = media ? mediaRows : stress ? stressRows : textRows;
  if (redesign && rows === textRows) rows = textRows.map((row) => row === textRows[2] ? seenExample : row);
  if (seen || clock) {
    rows = textRows.map((row) => row.mine ? {
      ...row, times: [row.times[0], row.times[1] || '14:52:01', '14:52:04'],
    } : row);
  }
  if (clock) rows = [...rows, ...queuedRows];
  document.documentElement.dataset.theme = theme;
  document.documentElement.dataset.layout = layout;
  phone.lang = language;
  phone.dir = language === 'fa' ? 'rtl' : 'ltr';
  const chromeCapture = clock ? 'en-dark-clock' : `${media ? 'media-' : ''}${language}-${theme}`;
  phone.style.setProperty('--chrome', `url("${capturePath}${chromeCapture}.png")`);
  one('#theme').textContent = theme === 'dark' ? 'Light' : 'Dark';
  one('#language').textContent = language === 'en' ? 'FA' : 'EN';
  one('#html-label').textContent = redesign ? 'Redesign' : 'Current layout in HTML';
  one('#fixture option[value="stress"]').disabled = !redesign;
  one('.reference').hidden = stress;
  const username = media ? 'qa_chat_media' : 'qa_chat_sample';
  one('#peer').textContent = username;
  one('#handle').textContent = clock ? 'Connecting…' : `@${username}`;
  one('#draft').placeholder = current.message;
  one('#draft').setAttribute('aria-label', current.message);
  if (redesign && one('#draft').value) one('#draft').dir = 'auto';
  else one('#draft').removeAttribute('dir');
  messages.replaceChildren(element('div', 'day', current.day), ...rows.map((row, index) => {
    const bubble = renderRow(row, current);
    if (redesign && index > 0 && Boolean(rows[index - 1].mine) === Boolean(row.mine)) bubble.classList.add('continues');
    return bubble;
  }));
  one('[data-capture="times"]').hidden = media || stress;
  one('[data-capture="seen"]').hidden = !marksAvailable;
  one('[data-capture="clock"]').hidden = !clockAvailable;
  setCapture(media || (nativeState === 'seen' && !seen) || (nativeState === 'clock' && !clock) ? 'chat' : nativeState);
  if (modal.open && activeRow) showTimes(activeRow);
  timeline.scrollTop = timeline.scrollHeight;
}

one('#theme').addEventListener('click', () => { theme = theme === 'dark' ? 'light' : 'dark'; render(); });
one('#language').addEventListener('click', () => { language = language === 'en' ? 'fa' : 'en'; render(); });
one('#draft').addEventListener('input', (event) => {
  if (!isRedesign()) return;
  if (event.target.value) event.target.dir = 'auto';
  else event.target.removeAttribute('dir');
});
if (!isRedesign() && fixture === 'stress') fixture = 'text';
one('#layout').value = layout;
one('#layout').addEventListener('change', (event) => {
  layout = event.target.value;
  if (!isRedesign() && fixture === 'stress') {
    fixture = 'text';
    one('#fixture').value = fixture;
  }
  render();
});
one('#fixture').value = fixture;
one('#fixture').addEventListener('change', (event) => {
  if (modal.open) modal.close();
  fixture = event.target.value;
  nativeState = 'chat';
  render();
});
for (const button of document.querySelectorAll('[data-capture]')) {
  button.addEventListener('click', () => {
    if (modal.open) modal.close();
    nativeState = button.dataset.capture;
    render();
    if (nativeState === 'times') showTimes(isRedesign() ? seenExample : textRows[2]);
  });
}
one('#close').addEventListener('click', () => modal.close());
modal.addEventListener('click', (event) => { if (event.target === modal) modal.close(); });
modal.addEventListener('close', () => {
  if (modal.open) return;
  activeStamp?.focus({ preventScroll: true });
  activeStamp = undefined;
  activeRow = undefined;
  if (nativeState === 'times') setCapture('chat');
});
document.addEventListener('keydown', (event) => { if (event.key === 'Escape' && modal.open) modal.close(); });
render();
