import { formatMoney, noun } from "./format.js";

export class Cart {
  constructor() {
    // Lines keep the order in which they were added.
    this.lines = [];
  }

  add(name, price) {
    this.lines.push({ name, price });
  }

  summary() {
    return this.lines.map((line) => `${line.name}: ${formatMoney(line.price)}`).join(", ");
  }

  count() {
    return `${this.lines.length} ${noun(this.lines.length)}`;
  }
}
