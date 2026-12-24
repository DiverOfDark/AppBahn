// The address of the CEL engine's WebAssembly module (vite.config.ts).
declare module "virtual:cel-wasm" {
  const url: string;
  export default url;
}
