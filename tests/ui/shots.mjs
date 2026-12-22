// Photographs the screens of the app, to look at them after a change:
//   node tests/ui/shots.mjs [part of the name] [language]     → tests/ui/out/shots/<theme>-<name>.png
import { mkdirSync, writeFileSync } from "node:fs";
import { bench, missing, out } from "./bench.mjs";
import { scenes } from "./scenes.mjs";

const [only = "", lang = "en"] = process.argv.slice(2);
if (missing()) throw new Error(`not installed: ${missing()}`);
const dir = `${out}shots${lang === "en" ? "" : "-" + lang}/`;
mkdirSync(dir, { recursive: true });
const { take, give, stop } = await bench({ dark: 3, light: 3 });
await Promise.all(
  Object.entries(scenes).filter(([name]) => name.includes(only)).flatMap(([name, scene]) =>
    ["dark", "light"].map(async (theme) => {
      const b = await take(theme);
      try {
        if (scene.size) await b.resize(...scene.size);
        await b.load(`${scene.load ?? ""}&lang=${lang}`);
        await scene.run?.(b);
        await b.settle();
      } catch (e) {
        console.log(`${theme} ${name}: ${e.message}`);
      }
      writeFileSync(`${dir}${theme}-${name}.png`, await b.shot());
      if (scene.size) await b.resize(1320, 840);
      const errors = await b.js(() => window.__errors);
      if (errors.length) console.log(`${theme} ${name}: page errors`, errors);
      give(b);
    }),
  ),
);
await stop();
console.log(dir);
