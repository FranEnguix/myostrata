import { formatPrice } from "./format.js";

export class Cart {
  constructor() {
    this.lines = [];
  }

  add(name, price) {
    this.lines.push({ name, price });
  }

  summary() {
    return this.lines.map((line) => `${line.name}: ${formatPrice(line.price)}`).join(", ");
  }
}
