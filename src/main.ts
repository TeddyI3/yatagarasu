// A single screen: no router or SvelteKit, just Svelte mounted here.
import { mount } from "svelte";
import App from "./App.svelte";
import { lang } from "#lib/i18n/index.js";
import { applyMotion } from "#lib/motion.js";

document.documentElement.lang = lang;
applyMotion();

mount(App, { target: document.getElementById("app")! });
