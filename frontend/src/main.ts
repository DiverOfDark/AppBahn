import "@appbahn/design/fonts.css";
import "@appbahn/design/tokens.css";
import "@appbahn/design/base.css";
import { mount } from "svelte";
import App from "./App.svelte";

mount(App, { target: document.getElementById("app")! });
