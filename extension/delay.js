// Shows each frame of the YouTube player a fixed time after the player did.
//
// Every new frame is copied aside. A canvas laid over the video, below
// YouTube's own controls, shows the copy that is `ms` old.
(() => {
  let settings = { on: false, ms: 0 };
  let video = null;
  let canvas = null;
  let context = null;
  let frameRequest = 0;
  let drawRequest = 0;
  let waiting = []; // copies not shown yet, oldest first
  let spare = []; // copies to reuse

  // Long delays hold many frames, so keep them smaller.
  const maxWidth = () => (settings.ms > 1000 ? 1280 : 1920);

  function keep(now, details) {
    frameRequest = video.requestVideoFrameCallback(keep);
    if (!video.videoWidth) return;
    const box = video.getBoundingClientRect();
    const width = Math.round(Math.min(video.videoWidth, box.width * devicePixelRatio, maxWidth())) || 1;
    const height = Math.max(1, Math.round((width * video.videoHeight) / video.videoWidth));
    const copy = spare.pop() ?? { canvas: new OffscreenCanvas(width, height) };
    if (copy.canvas.width !== width || copy.canvas.height !== height) {
      copy.canvas.width = width;
      copy.canvas.height = height;
    }
    copy.context ??= copy.canvas.getContext('2d', { alpha: false });
    copy.context.drawImage(video, 0, 0, width, height);
    copy.time = details.expectedDisplayTime ?? now;
    waiting.push(copy);
    // A hidden tab stops drawing; do not let copies pile up.
    while (waiting.length && copy.time - waiting[0].time > settings.ms + 500) spare.push(waiting.shift());
    if (!canvas.dataset.started) {
      // Until the first copy is due, hold a still picture.
      canvas.dataset.started = 'yes';
      paint(copy);
    }
  }

  function paint(copy) {
    if (canvas.width !== copy.canvas.width || canvas.height !== copy.canvas.height) {
      canvas.width = copy.canvas.width;
      canvas.height = copy.canvas.height;
    }
    context.drawImage(copy.canvas, 0, 0);
  }

  function draw(now) {
    drawRequest = requestAnimationFrame(draw);
    let due = null;
    while (waiting.length && waiting[0].time + settings.ms <= now) {
      if (due) spare.push(due);
      due = waiting.shift();
    }
    if (due) {
      paint(due);
      spare.push(due);
    }
    if (spare.length > 4) spare.length = 4;
    for (const side of ['left', 'top', 'width', 'height']) {
      if (canvas.style[side] !== video.style[side]) canvas.style[side] = video.style[side];
    }
  }

  function stop() {
    if (!video) return;
    video.cancelVideoFrameCallback(frameRequest);
    cancelAnimationFrame(drawRequest);
    canvas.remove();
    waiting = [];
    spare = [];
    video = canvas = context = null;
  }

  function start(element) {
    video = element;
    canvas = document.createElement('canvas');
    canvas.style.cssText = 'position:absolute;pointer-events:none;object-fit:contain;background:#000';
    context = canvas.getContext('2d', { alpha: false });
    video.after(canvas);
    frameRequest = video.requestVideoFrameCallback(keep);
    drawRequest = requestAnimationFrame(draw);
  }

  // YouTube replaces parts of the page as you browse, so look regularly.
  function check() {
    const wanted = settings.on && settings.ms > 0 ? document.querySelector('#movie_player video') : null;
    if (video && (video !== wanted || !canvas.isConnected)) stop();
    if (wanted && !video) start(wanted);
  }

  chrome.storage.local.get({ on: false, ms: 600 }).then((saved) => {
    settings = saved;
    check();
  });
  chrome.storage.onChanged.addListener((changes) => {
    for (const [key, change] of Object.entries(changes)) settings[key] = change.newValue;
    check();
  });
  setInterval(check, 1000);
})();
