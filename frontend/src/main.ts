import "@appbahn/design/fonts.css";
import "@appbahn/design/tokens.css";
import "@appbahn/design/base.css";
import { mount } from "svelte";
import App from "./App.svelte";

const app = mount(App, {
  target: document.getElementById("app")!,
});

export default app;
