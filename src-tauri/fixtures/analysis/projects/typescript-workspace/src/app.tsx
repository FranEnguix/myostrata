import { Shapes, Widget } from "@acme/shared";
import logo from "./logo.svg";

const Legacy = require("./legacy");

export function App(props: { globals: AppGlobals }) {
  const legacy = new Legacy();
  const circle = new Shapes.Circle();
  return <Widget src={logo} />;
}
