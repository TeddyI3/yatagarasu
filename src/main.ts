// A single screen: no router or SvelteKit, just Svelte mounted here.
import { mount } from "svelte";
import App from "./App.svelte";
import { lang } from "#lib/i18n/index.js";

document.documentElement.lang = lang;

mount(App, { target: document.getElementById("app")! });
