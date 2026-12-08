import React from "react";
import { Shape } from "./shapes";
import { Toolbar, Panels } from "./ui";

export interface ViewProps {
  shapes: Shape[];
}

export function ShapeView({ shapes }: ViewProps) {
  const Local = Panels.Side;
  return (
    <div className="view">
      <Toolbar.Button onClick={() => reset()} />
      <Local />
      {shapes.map((shape) => <ShapeRow key={shape.name} shape={shape} />)}
    </div>
  );
}

const ShapeRow = ({ shape }: { shape: Shape }) => <span>{shape.name}</span>;

export default ShapeView;
