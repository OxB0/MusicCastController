const on = document.getElementById('on');
const ms = document.getElementById('ms');
const shown = document.getElementById('shown');

const show = () => (shown.textContent = `${(ms.value / 1000).toFixed(2)} s`);
const save = () => {
  show();
  chrome.storage.local.set({ on: on.checked, ms: Number(ms.value) });
};

chrome.storage.local.get({ on: false, ms: 600 }).then((saved) => {
  on.checked = saved.on;
  ms.value = saved.ms;
  show();
});
on.addEventListener('change', save);
ms.addEventListener('input', save);
for (const button of document.querySelectorAll('[data-by]')) {
  button.addEventListener('click', () => {
    ms.value = Number(ms.value) + Number(button.dataset.by);
    save();
  });
}
