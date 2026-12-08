interface AppGlobals {
  version: string;
}

declare module "*.svg" {
  const url: string;
  export default url;
}
