const guide = document.querySelector("main");
const search = document.querySelector("input");
const nav = document.querySelector("nav");
const chapters = document.querySelector("#chapters");
const results = document.querySelector(".results");
const sections = [...document.querySelectorAll("section")];
const states = document.getElementById("states");
for (const [id, state] of Object.entries(guardianStates)) {
  const item = document.createElement("div");
  item.id = `state-${id}`;
  item.className = `explanation ${state.tone}`;
  const title = document.createElement("h3");
  title.textContent = state.label;
  const meaning = document.createElement("p");
  meaning.textContent = state.meaning;
  const action = document.createElement("p");
  action.textContent = state.action;
  const prefix = document.createElement("strong");
  prefix.textContent = "怎么做：";
  action.prepend(prefix);
  item.append(title, meaning, action);
  states.append(item);
}
const explanations = [...states.querySelectorAll(".explanation")];
for (const icon of document.querySelectorAll("[data-icon]:not(section)")) {
  icon.ariaHidden = "true";
  icon.innerHTML = icons[icon.dataset.icon];
}
for (const section of sections) {
  const button = document.createElement("button");
  button.innerHTML = icons[section.dataset.icon];
  button.append(section.dataset.title);
  button.addEventListener("click", () => jump(section));
  nav.append(button);
  chapters.add(new Option(section.dataset.title, section.id));
}
function sync() {
  const visible = sections.filter((s) => !s.hidden);
  const top = guide.getBoundingClientRect().top + results.offsetHeight + 30;
  const current =
    visible.findLast((s) => s.getBoundingClientRect().top <= top) || visible[0];
  chapters.value = current?.id || "";
  for (const [i, button] of [...nav.children].entries()) {
    if (sections[i] === current)
      button.setAttribute("aria-current", "location");
    else button.removeAttribute("aria-current");
  }
}
function jump(section) {
  guide.scrollTop +=
    section.getBoundingClientRect().top -
    guide.getBoundingClientRect().top -
    results.offsetHeight;
  sync();
}
function filter() {
  const term = search.value.trim().toLowerCase();
  const matches = explanations.filter((item) => item.textContent.toLowerCase().includes(term));
  for (const item of explanations) {
    item.classList.remove("selected");
    item.hidden = matches.length > 0 && !matches.includes(item);
  }
  const ranges = [];
  let count = 0;
  for (const [i, s] of sections.entries()) {
    const match = [s.dataset.title, s.dataset.keywords, s.textContent].some(
      (text) => text.toLowerCase().includes(term),
    );
    s.hidden = nav.children[i].hidden = chapters.options[i].hidden = !match;
    if (!match) continue;
    count++;
    if (!term || !CSS.highlights || !window.Highlight) continue;
    const walker = document.createTreeWalker(s, NodeFilter.SHOW_TEXT);
    while (walker.nextNode()) {
      const node = walker.currentNode;
      const text = node.data.toLowerCase();
      for (
        let p = text.indexOf(term);
        p >= 0;
        p = text.indexOf(term, p + term.length)
      ) {
        const range = new Range();
        range.setStart(node, p);
        range.setEnd(node, p + term.length);
        ranges.push(range);
      }
    }
  }
  if (CSS.highlights && window.Highlight)
    CSS.highlights.set("matches", new Highlight(...ranges));
  results.hidden = !term;
  results.querySelector("span").textContent = `找到 ${count} 个相关章节`;
  document.querySelector("#empty").hidden = count !== 0;
  chapters.disabled = !count;
  guide.scrollTop = 0;
  sync();
}
function showTopic(id) {
  search.value = "";
  filter();
  const item = explanations.find((row) => row.id === id);
  item?.classList.add("selected");
  jump(item || sections.find((s) => s.id === id) || sections[0]);
}
search.addEventListener("input", filter);
chapters.addEventListener("change", () =>
  jump(document.getElementById(chapters.value)),
);
guide.addEventListener("scroll", sync);
window.addEventListener("resize", sync);
results
  .querySelector("button")
  .addEventListener("click", () => showTopic(chapters.value));
document.addEventListener("keydown", (e) => {
  if (e.ctrlKey && e.key.toLowerCase() === "f") {
    e.preventDefault();
    search.select();
  } else if (e.key === "Escape" && search.value) {
    e.preventDefault();
    showTopic(chapters.value);
  }
});
window.addEventListener("guardian-topic", (e) => showTopic(e.detail));
showTopic(window.guardianTopic);
