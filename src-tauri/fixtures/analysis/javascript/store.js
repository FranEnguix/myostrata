/**
 * @file In-memory store for drafts.
 */

const path = require("path");
const { readFile, writeFile: write } = require("./io");
import EventEmitter, { once } from "events";
import * as util from "./util.js";
import "./polyfills.js";

export { Draft as default, Store };
export { format } from "./format.js";
export * from "./types.js";
export * as constants from "./constants.js";

/** Largest draft size in bytes. */
export const MAX_SIZE = 1024;
let counter = 0;

/** A single draft. */
class Draft extends EventEmitter {
  static #count = 0;
  title = "";
  #body;

  constructor(title, body) {
    super();
    this.title = title;
    this.#body = body;
    this.createdAt = Date.now();
    const helper = () => {
      this.viaArrow = true;
    };
  }

  /** The body length. */
  get size() {
    return this.#body.length;
  }

  set size(value) {}

  static create(title) {
    return new Draft(title, util.empty());
  }

  async *chunks() {}

  #validate() {
    return checkSize(this.#body);
  }
}

class Store extends mixin(Base, Events) {
  static {
    registerStore();
  }

  save(draft) {
    const file = path.join("drafts", draft.title);
    return write(file, draft);
  }
}

function checkSize(body) {
  return body.length <= MAX_SIZE;
}

export const load = async (name) => {
  const data = await readFile(name);
  return Draft.create(data);
};

const Legacy = class OldStore {
  run() {}
};

export default function () {}

module.exports = Store;
module.exports.helper = checkSize;
exports.legacy = Legacy;
