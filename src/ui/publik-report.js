// SplatCrab desktop: Report a Bug (docs/modules/18-publik.md).
//
// The round button at the top right and the page it opens. The page is a
// <dialog> of index.html's; this script fills in the two icons, keeps the
// text, the address and the screenshots until they are sent, and hands the
// report to this page's own server, POST /report, which sends it to
// publik's /api/report with the listing's slug. The page itself reaches no
// other server: its Content-Security-Policy lets it reach none.
//
// Everything that goes with a report is on the page before it is sent:
// what the server says about the program and the system, the window's size
// and the kind and place of the page's own last errors, never their text,
// so nothing of the user's can be in one. A screenshot is drawn again as a
// smaller JPEG, which leaves its file's name and details behind.
//
// The requests do not go through app.js's queue: a report must be possible
// while an entry runs, one that never ends included.

'use strict';

(function () {
  const LEAST = 10; // characters of text
  const PICTURES = 3;
  const LONGEST = 1600; // pixels of a screenshot's longer side
  const MOST_BASE64 = 1600000; // of one screenshot, so three fit a report

  const BUG =
    'M8 12a4 4 0 0 1 8 0v4a4 4 0 0 1-8 0Z M12 12v8 M9.5 8.3a2.5 2.5 0 0 1 5 0 M8 14H3.5 ' +
    'M20.5 14H16 M8.3 10.8 5 8.5 M15.7 10.8 19 8.5 M8.5 17.8 5.5 20 M15.5 17.8l3 2.2';
  const CROSS = 'M6 6l12 12 M18 6 6 18';

  function byId(id) {
    return document.getElementById(id);
  }

  const page = byId('report');
  const open = byId('report-open');
  const close = byId('report-close');
  const fields = byId('report-fields');
  const text = byId('report-text');
  const pictureList = byId('report-pictures');
  const add = byId('report-add');
  const file = byId('report-file');
  const email = byId('report-email');
  const also = byId('report-also');
  const keyNote = byId('report-key');
  const sent = byId('report-sent');
  const reply = byId('report-reply');
  const problem = byId('report-problem');
  const send = byId('report-send');

  // '', 'sending' or 'sent'.
  let state = '';
  let about = 'SplatCrab';
  let asked = false;
  const pictures = []; // canvases, each with its JPEG in base64

  function icon(path, size) {
    const ns = 'http://www.w3.org/2000/svg';
    const svg = document.createElementNS(ns, 'svg');
    const attributes = {
      viewBox: '0 0 24 24',
      width: size,
      height: size,
      fill: 'none',
      stroke: 'currentColor',
      'stroke-width': 2,
      'stroke-linecap': 'round',
      'stroke-linejoin': 'round',
      'aria-hidden': 'true',
    };
    Object.keys(attributes).forEach(function (name) {
      svg.setAttribute(name, attributes[name]);
    });
    const line = document.createElementNS(ns, 'path');
    line.setAttribute('d', path);
    svg.appendChild(line);
    return svg;
  }

  // ---- The page's own errors ----------------------------------------------

  // The last five, each its kind and its place in the page's scripts.
  const faults = [];

  function fault(error, place) {
    const name = error && typeof error.name === 'string' ? error.name : 'Error';
    const found = /\/([\w-]+\.js):(\d+)/.exec(place || (error && error.stack) || '');
    const line = name.replace(/\W/g, '').slice(0, 40) + (found ? ' at ' + found[1] + ':' + found[2] : '');
    if (faults[faults.length - 1] !== line) {
      faults.push(line);
      faults.splice(0, faults.length - 5);
    }
  }

  window.addEventListener('error', function (ev) {
    fault(ev.error, ev.filename + ':' + ev.lineno);
  });
  window.addEventListener('unhandledrejection', function (ev) {
    fault(ev.reason, '');
  });

  // ---- The request --------------------------------------------------------

  // The answer of this page's server; a refusal by it is thrown.
  async function ask(request) {
    const answer = await fetch('/report', {
      method: 'POST',
      headers: {
        'Content-Type': 'application/json',
        'X-SplatCrab-Token': location.hash.slice(1),
      },
      body: JSON.stringify(request),
      cache: 'no-store',
    });
    if (!answer.ok) {
      throw new Error(answer.statusText);
    }
    return answer.json();
  }

  function details() {
    const lines = [about + ', in a window of ' + window.innerWidth + ' x ' + window.innerHeight];
    if (faults.length > 0) {
      lines.push('Errors of the page: ' + faults.join(', '));
    }
    return lines.join('\n');
  }

  async function submit() {
    if (state === 'sent') {
      page.close();
      return;
    }
    if (state === 'sending') {
      return;
    }
    problem.textContent = '';
    if (!email.checkValidity()) {
      problem.textContent = 'Check the email address.';
      email.focus();
      return;
    }
    state = 'sending';
    show();
    let error = 'The report was not sent: SplatCrab does not answer. Is it still running?';
    let done = false;
    try {
      const answer = await ask({
        op: 'send',
        text: text.value,
        also: also.textContent,
        email: email.value.trim(),
        screenshots: pictures.map(function (canvas) {
          return canvas.jpeg;
        }),
      });
      done = answer.ok;
      error = answer.error;
    } catch (e) {
      // `error` says so already.
    }
    state = done ? 'sent' : '';
    if (done) {
      reply.hidden = email.value.trim() === '';
      text.value = '';
      pictures.length = 0;
      drawPictures();
    } else {
      problem.textContent = error + ' Your text stays here.';
    }
    show();
    if (done) {
      send.focus();
    }
  }

  // ---- Screenshots --------------------------------------------------------

  async function addPictures(files) {
    problem.textContent = '';
    for (const one of files) {
      if (pictures.length === PICTURES || state !== '') {
        break;
      }
      try {
        const picture = await createImageBitmap(one);
        const scale = Math.min(1, LONGEST / Math.max(picture.width, picture.height));
        const canvas = document.createElement('canvas');
        canvas.width = Math.max(1, Math.round(picture.width * scale));
        canvas.height = Math.max(1, Math.round(picture.height * scale));
        const pen = canvas.getContext('2d');
        // A JPEG has no transparency: what shows through is paper.
        pen.fillStyle = '#fff';
        pen.fillRect(0, 0, canvas.width, canvas.height);
        pen.drawImage(picture, 0, 0, canvas.width, canvas.height);
        for (let quality = 0.8; quality > 0.1; quality -= 0.2) {
          canvas.jpeg = canvas.toDataURL('image/jpeg', quality).split(',')[1];
          if (canvas.jpeg.length <= MOST_BASE64) {
            break;
          }
        }
        pictures.push(canvas);
      } catch (e) {
        problem.textContent = 'This picture does not open.';
      }
    }
    drawPictures();
  }

  function drawPictures() {
    pictureList.replaceChildren();
    pictures.forEach(function (canvas, k) {
      const holder = document.createElement('span');
      canvas.setAttribute('role', 'img');
      canvas.setAttribute('aria-label', 'Screenshot ' + (k + 1));
      const remove = document.createElement('button');
      remove.type = 'button';
      remove.className = 'round';
      remove.setAttribute('aria-label', 'Remove Screenshot ' + (k + 1));
      remove.appendChild(icon(CROSS, 14));
      remove.addEventListener('click', function () {
        pictures.splice(k, 1);
        drawPictures();
        add.focus();
      });
      holder.append(canvas, remove);
      pictureList.appendChild(holder);
    });
    add.hidden = pictures.length === PICTURES;
  }

  // ---- The page -----------------------------------------------------------

  function show() {
    fields.hidden = state === 'sent';
    fields.inert = state === 'sending';
    sent.hidden = state !== 'sent';
    send.textContent = { '': 'Send Report', sending: 'Sending...', sent: 'Done' }[state];
    send.disabled = state === 'sending' || (state === '' && text.value.trim().length < LEAST);
  }

  function openReport() {
    if (page.open) {
      return;
    }
    if (state === 'sent') {
      state = '';
    }
    also.textContent = details();
    show();
    page.showModal();
    text.focus();
    if (!asked) {
      asked = true;
      ask({ op: 'details' })
        .then(function (answer) {
          about = answer.about;
          keyNote.hidden = !answer.key;
          // Never under a report that is on its way or sent.
          if (state === '') {
            also.textContent = details();
          }
        })
        .catch(function () {
          asked = false;
        });
    }
  }

  open.appendChild(icon(BUG, 20));
  close.appendChild(icon(CROSS, 20));
  open.addEventListener('click', openReport);
  close.addEventListener('click', function () {
    page.close();
  });
  send.addEventListener('click', submit);
  text.addEventListener('input', show);
  add.addEventListener('click', function () {
    file.click();
  });
  file.addEventListener('change', function () {
    addPictures(Array.from(file.files)).then(function () {
      file.value = '';
    });
  });
  page.addEventListener('paste', function (ev) {
    if (ev.clipboardData.files.length > 0) {
      ev.preventDefault();
      addPictures(Array.from(ev.clipboardData.files));
    }
  });
  // Without these two, a picture dropped on the page would replace it.
  page.addEventListener('dragover', function (ev) {
    ev.preventDefault();
  });
  page.addEventListener('drop', function (ev) {
    ev.preventDefault();
    addPictures(Array.from(ev.dataTransfer.files));
  });
  drawPictures();
  show();
})();
