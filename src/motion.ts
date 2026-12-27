/** Every movement in the app. Springs are sampled once and shared with the stylesheet. */

const reduced = matchMedia("(prefers-reduced-motion: reduce)");

/** A CSS `linear()` easing that follows a damped spring from 0 to 1. */
function spring(damping: number, turns: number): string {
  const points = Array.from({ length: 41 }, (_, i) => {
    const t = i / 40;
    const value = 1 - Math.exp(-damping * t) * Math.cos(turns * 2 * Math.PI * t);
    return i === 40 ? "1" : value.toFixed(4);
  });
  return `linear(${points.join(", ")})`;
}

export const SNAP = spring(7, 0.9);
export const BOUNCE = spring(5, 1.6);
document.documentElement.style.setProperty("--snap", SNAP);
document.documentElement.style.setProperty("--bounce", BOUNCE);

/** Like `animate`, but does nothing when the user turned animations off. */
export function play(el: Element, frames: Keyframe[], options: KeyframeAnimationOptions): Promise<void> {
  if (reduced.matches) return Promise.resolve();
  return el.animate(frames, options).finished.then(
    () => undefined,
    () => undefined,
  );
}

/**
 * One slab per group that travels to whatever is under the pointer or has keyboard focus,
 * in place of a separate hover color on each item.
 */
export function slab(group: HTMLElement, selector: string) {
  const el = document.createElement("span");
  el.className = "slab";
  el.setAttribute("aria-hidden", "true");
  group.prepend(el);
  let current: HTMLElement | null = null;

  const place = () => {
    if (!current?.isConnected) return hide();
    // Relative to the group, and correct inside a scrolled one.
    const [item, box] = [current.getBoundingClientRect(), group.getBoundingClientRect()];
    el.style.width = `${item.width}px`;
    el.style.height = `${item.height}px`;
    el.style.translate = `${item.left - box.left}px ${item.top - box.top}px`;
  };
  const sizes = new ResizeObserver(place);
  function hide() {
    current = null;
    sizes.disconnect();
    el.classList.remove("on");
    group.querySelectorAll(".lit").forEach((item) => item.classList.remove("lit"));
  }
  function show(item: HTMLElement) {
    if (item === current) return;
    const arriving = !current;
    group.querySelectorAll(".lit").forEach((other) => other.classList.remove("lit"));
    sizes.disconnect();
    current = item;
    item.classList.add("lit");
    el.dataset.on = item.id;
    if (arriving) {
      // Grow in place instead of flying in from the last spot.
      el.classList.add("still");
      place();
      void el.offsetWidth;
      el.classList.remove("still");
    }
    place();
    sizes.observe(item);
    el.classList.add("on");
  }

  const find = (ev: Event) => (ev.target as HTMLElement).closest<HTMLElement>(selector);
  group.addEventListener("pointerover", (ev) => {
    const item = find(ev);
    if (item && group.contains(item)) show(item);
  });
  group.addEventListener("pointerleave", hide);
  group.addEventListener("focusin", (ev) => {
    const item = find(ev);
    if (item && (ev.target as HTMLElement).matches(":focus-visible")) show(item);
  });
  group.addEventListener("focusout", hide);
  return place;
}

/** Ink spreads in a button from where the pointer enters, and drains to where it leaves. */
export function inkButtons() {
  const aim = (ev: PointerEvent) => {
    const button = (ev.target as Element).closest?.<HTMLElement>(".btn");
    if (!button || button.contains(ev.relatedTarget as Node | null)) return;
    const box = button.getBoundingClientRect();
    button.style.setProperty("--x", `${ev.clientX - box.left}px`);
    button.style.setProperty("--y", `${ev.clientY - box.top}px`);
    button.classList.toggle("inked", ev.type === "pointerover");
  };
  document.addEventListener("pointerover", aim);
  document.addEventListener("pointerout", aim);
}

/** Letters drop into place one after another. Screen readers get the plain text. */
export function setLetters(el: HTMLElement, text: string) {
  if (el.dataset.text === text) return;
  el.dataset.text = text;
  const plain = Object.assign(document.createElement("span"), { className: "sr", textContent: text });
  const letters = document.createElement("span");
  letters.setAttribute("aria-hidden", "true");
  // Words stay whole when the line wraps.
  let index = 0;
  text.split(" ").forEach((word, i) => {
    if (i) letters.append(" ");
    const whole = Object.assign(document.createElement("span"), { className: "word" });
    for (const char of word) {
      const letter = Object.assign(document.createElement("span"), { className: "letter", textContent: char });
      whole.append(letter);
      void play(letter, [{ transform: "translateY(110%) rotate(12deg)" }, { transform: "none" }], {
        duration: 620,
        delay: index++ * 22,
        easing: SNAP,
        fill: "backwards",
      });
    }
    letters.append(whole);
  });
  el.replaceChildren(plain, letters);
}

export type LockState = "idle" | "checking" | "locked" | "free" | "error";

const TICKS = 60;

export function padlock(pane: HTMLElement, wash: HTMLElement) {
  const get = <T extends Element>(selector: string) => pane.querySelector<T>(selector)!;
  const lock = get<SVGElement>(".lock");
  const body = get<SVGGElement>(".body");
  const shackle = get<SVGPathElement>(".shackle");
  const count = get<SVGTextElement>("#count");
  const dial = get<SVGGElement>(".dial");
  const ticks = Array.from({ length: TICKS }, (_, i) => {
    const tick = document.createElementNS("http://www.w3.org/2000/svg", "line");
    const long = i % 5 === 0;
    tick.setAttribute("y1", "-158");
    tick.setAttribute("y2", long ? "-142" : "-150");
    tick.setAttribute("transform", `rotate(${(i * 360) / TICKS})`);
    if (long) tick.classList.add("long");
    dial.append(tick);
    return tick;
  });

  let state: LockState | null = null;
  let shown = "";
  let angle = 0;

  /** The dial turns by whole ticks, like a combination lock. */
  function turn(by: number, duration: number) {
    const from = angle;
    angle += (by * 360) / TICKS;
    dial.style.rotate = `${angle}deg`;
    void play(dial, [{ rotate: `${from}deg` }, { rotate: `${angle}deg` }], { duration, easing: SNAP });
  }

  function flood() {
    const tone = getComputedStyle(document.body).getPropertyValue("--tone");
    const box = pane.getBoundingClientRect();
    const from = lock.getBoundingClientRect();
    const at = `${from.left + from.width / 2 - box.left}px ${from.top + from.height * 0.6 - box.top}px`;
    const wave = Object.assign(document.createElement("div"), { className: "wave" });
    wave.style.background = tone;
    wash.append(wave);
    void play(wave, [{ clipPath: `circle(0 at ${at})` }, { clipPath: `circle(150vmax at ${at})` }], {
      duration: 900,
      easing: "cubic-bezier(0.3, 0, 0.2, 1)",
    }).then(() => {
      // The newest wave is on top and stays as the background.
      while (wash.firstChild && wash.firstChild !== wave) wash.firstChild.remove();
    });
  }

  function setState(next: LockState) {
    if (next === state) return;
    const first = state === null;
    state = next;
    document.body.dataset.state = next;
    flood();
    if (first) return;
    if (next === "locked") {
      // The shackle slams, the case takes the hit.
      void play(shackle, [{ transform: "translateY(-34px)" }, { transform: "none" }], {
        duration: 260,
        easing: "cubic-bezier(0.7, 0, 1, 0.6)",
      });
      void play(
        body,
        [
          { transform: "none" },
          { transform: "translateY(9px) scale(1.05, 0.93)", offset: 0.25 },
          { transform: "translateY(-4px) scale(0.98, 1.03)", offset: 0.55 },
          { transform: "none" },
        ],
        { duration: 420, delay: 230, easing: "ease-out" },
      );
      turn(17, 900);
    } else if (next === "free") {
      turn(-23, 1200);
      void play(body, [{ transform: "none" }, { transform: "translateY(-16px)", offset: 0.3 }, { transform: "none" }], {
        duration: 700,
        easing: "cubic-bezier(0.3, 0, 0.3, 1)",
      });
      ticks.forEach((tick, i) => {
        void play(
          tick,
          [{ translate: "0 0" }, { translate: "0 -34px", opacity: 0, offset: 0.45 }, { translate: "0 0" }],
          { duration: 900, delay: (i % 5) * 24, easing: "cubic-bezier(0.2, 0.7, 0.2, 1)" },
        );
      });
    } else if (next === "error") {
      shake();
    } else {
      turn(9, 800);
    }
  }

  function shake() {
    const frames = [0, -9, 8, -6, 4, -2, 0].map((x) => ({ transform: `translateX(${x}px) rotate(${x / 3}deg)` }));
    void play(body, frames, { duration: 460, easing: "ease-in-out" });
  }

  function setCount(value: number) {
    const text = value ? String(value) : "";
    if (text === shown) return;
    const drop = shown !== "" && value < Number(shown);
    shown = text;
    count.textContent = text;
    count.style.fontSize = text.length > 2 ? "46px" : "";
    if (!text) return;
    void play(
      count,
      [{ transform: `translateY(${drop ? -70 : 70}px)` }, { transform: "none" }],
      { duration: 620, easing: SNAP },
    );
    // Each process that lets go turns the dial.
    if (drop) {
      turn(-6, 700);
      void play(shackle, [{ transform: "none" }, { transform: "translateY(-10px)", offset: 0.3 }, { transform: "none" }], {
        duration: 420,
        easing: "ease-out",
      });
    }
  }

  // The lock leans toward the pointer.
  pane.addEventListener("pointermove", (ev) => {
    if (reduced.matches) return;
    const box = lock.getBoundingClientRect();
    const x = (ev.clientX - box.left - box.width / 2) / innerWidth;
    const y = (ev.clientY - box.top - box.height / 2) / innerHeight;
    lock.style.setProperty("--lean-x", x.toFixed(3));
    lock.style.setProperty("--lean-y", y.toFixed(3));
  });
  pane.addEventListener("pointerleave", () => {
    lock.style.setProperty("--lean-x", "0");
    lock.style.setProperty("--lean-y", "0");
  });
  body.addEventListener("pointerenter", () => {
    turn(3, 600);
    if (state === "free") return;
    void play(
      shackle,
      [{ transform: "none" }, { transform: "translateY(-9px)", offset: 0.35 }, { transform: "none" }],
      { duration: 480, easing: "cubic-bezier(0.3, 0, 0.3, 1)" },
    );
  });

  return { setState, setCount, shake, turn };
}

/** Removed rows are pulled out like a key, then the gap closes. */
export function pullOut(row: HTMLElement) {
  row.inert = true;
  row.classList.add("leaving");
  const height = row.offsetHeight;
  void play(
    row,
    [
      { height: `${height}px`, transform: "none", opacity: 1 },
      { height: `${height}px`, transform: "translateX(-10px)", opacity: 1, offset: 0.2 },
      { height: `${height}px`, transform: "translateX(60%)", opacity: 0, offset: 0.65 },
      { height: "0px", transform: "translateX(60%)", opacity: 0 },
    ],
    { duration: 460, easing: "cubic-bezier(0.4, 0, 0.2, 1)" },
  ).then(() => row.remove());
}

export function unfold(panel: HTMLElement) {
  const inner = panel.firstElementChild!;
  void play(panel, [{ height: "0px" }, { height: `${panel.offsetHeight}px` }], { duration: 520, easing: SNAP });
  [...inner.children].forEach((part, i) => {
    void play(part, [{ transform: "translateY(-14px)", opacity: 0 }, { transform: "none", opacity: 1 }], {
      duration: 420,
      delay: 60 + i * 50,
      easing: SNAP,
      fill: "backwards",
    });
  });
}

export function fold(panel: HTMLElement) {
  panel.inert = true;
  void play(panel, [{ height: `${panel.offsetHeight}px`, opacity: 1 }, { height: "0px", opacity: 0 }], {
    duration: 240,
    easing: "cubic-bezier(0.5, 0, 0.2, 1)",
  }).then(() => panel.remove());
}
