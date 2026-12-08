/**
 * Shapes and their contracts.
 * @packageDocumentation
 */

import type { Canvas } from "./canvas";
import Base, { Scale as S, type Unit } from "../core/base";
import * as units from "../core/units";
import fs = require("fs");

export type { Unit } from "../core/base";

/** Something that can be drawn. */
export interface Drawable<T = Canvas> extends Base.Renderable, Sized<T> {
  readonly id: string;
  label?: string;
  draw(target: T): void;
  [key: string]: unknown;
  (scale: S): Drawable<T>;
  new (id: string): Drawable<T>;
}

export enum Color {
  Red = "red",
  Green = "green",
  Blue,
}

export const enum Flags { None = 0, Dirty = 1 << 0 }

export type ShapeMap<K extends string> = Map<K, Shape<units.Meters>>;

/** A shape with an area. */
export abstract class Shape<U extends Unit = units.Meters> extends Base<U> implements Drawable, Comparable<Shape> {
  static count = 0;
  private cache?: Map<string, U>;
  protected readonly scale: S;

  constructor(public readonly name: string, private origin: Point, scale: S) {
    super();
    this.scale = scale;
  }

  abstract area(): number;

  compare(other: Shape): number;
  compare(other: Shape, strict: boolean): number;
  compare(other: Shape, strict = false): number {
    return compareAreas(this, other, strict);
  }

  get perimeter(): number {
    return 0;
  }

  @memoize()
  protected describe<V>(value: V): string {
    const formatter: Formatter<V> = new units.Formatter<V>();
    return formatter.format(value as Printable);
  }

  draw(target: Canvas): void {}
}

export function compareAreas(a: Shape, b: Shape, strict?: boolean): number;
export function compareAreas(a: Shape, b: Shape): number {
  return a.area() - b.area();
}

export namespace Geometry {
  export const ORIGIN: Point = { x: 0, y: 0 };
  export namespace Nested {
    export function unit(): Shape | undefined {
      return undefined;
    }
  }
}

declare module "legacy-shapes" {
  export function draw(): void;
}

declare global {
  interface Window {
    shapes: Shape[];
  }
}

@register("circle")
export default class Circle extends Shape {
  area(): number {
    return Math.PI;
  }
}
