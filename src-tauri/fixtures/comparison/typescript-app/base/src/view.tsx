import type { Shape } from "./model";

export function ShapeArea({ shape }: { shape: Shape }) {
  return <span>{shape.area().toFixed(1)}</span>;
}
