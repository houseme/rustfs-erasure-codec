const get = id => document.getElementById(id);
const url = new URL(location.href);
let english = url.searchParams.get('lang') !== 'zh';
const translations = document.querySelectorAll('[data-zh]');
for (const node of translations) node.dataset.en = node.textContent;

const shards = Array.from({length: 8}, (_, index) => {
  const button = document.createElement('button');
  button.textContent = index < 6 ? 'D' + (index + 1) : 'P' + (index - 5);
  if (index >= 6) button.className = 'parity';
  button.ariaPressed = 'false';
  button.onclick = () => {
    button.ariaPressed = String(button.ariaPressed !== 'true');
    repaired = false;
    update();
  };
  get('shards').append(button);
  return button;
});
let repaired = false;

function update() {
  const count = shards.filter(button => button.ariaPressed === 'true').length;
  const zh = repaired ? '重建完成' : count > 2 ? '剩余分片不足，无法重建' : count ? '可以重建' : '分片完好';
  const en = repaired ? 'Reconstructed' : count > 2 ? 'Too few shards to recover' : count ? 'Recoverable' : 'All intact';
  get('status').textContent = english ? `${count} missing · ${en}` : `丢失 ${count} 片 · ${zh}`;
  get('repair').disabled = !count || count > 2;
}
for (const id of ['reset', 'repair']) {
  get(id).onclick = () => {
    repaired = id === 'repair';
    for (const button of shards) button.ariaPressed = 'false';
    update();
  };
}

function translate() {
  document.documentElement.lang = english ? 'en' : 'zh-CN';
  document.title = 'RustFS Erasure Codec · ' + (english ? 'Reed-Solomon erasure coding for Rust' : 'Rust Reed-Solomon 纠删码库');
  for (const node of translations) node.textContent = english ? node.dataset.en : node.dataset.zh;
  update();
}
get('lang').onclick = () => {
  english = !english;
  const current = new URL(location.href);
  current.searchParams.set('lang', english ? 'en' : 'zh');
  if (location.protocol !== "file:") history.replaceState(null, "", current);
  translate();
};
translate();

function toggleMenu() {
  get('menu').ariaExpanded = String(get('nav').classList.toggle('open'));
}
get('menu').onclick = toggleMenu;
get('nav').onclick = () => {
  if (get('nav').classList.contains('open')) toggleMenu();
};

for (const button of document.querySelectorAll('[data-copy]')) {
  button.onclick = async () => {
    const code = get(button.dataset.copy);
    try {
      await navigator.clipboard.writeText(code.textContent);
      const original = button.innerHTML;
      button.disabled = true;
      button.textContent = '✓';
      setTimeout(() => {
        button.innerHTML = button.dataset.en ? (english ? button.dataset.en : button.dataset.zh) : original;
        button.disabled = false;
      }, 1400);
    } catch {
      window.getSelection().selectAllChildren(code);
    }
  };
}
