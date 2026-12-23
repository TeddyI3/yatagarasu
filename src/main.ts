// A single screen: no router or SvelteKit, just Svelte mounted here.
import { mount } from "svelte";
import App from "./App.svelte";
import { lang } from "#lib/i18n/index.js";
import { startMotion } from "#lib/motion.js";
import { app } from "#lib/state.svelte.js";

document.documentElement.lang = lang;
startMotion();
app.startTheme();

mount(App, { target: document.getElementById("app")! });
