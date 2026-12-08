import * as path from "node:path";
import React from "react";
import type { Config } from "@acme/shared";
import { Role, User } from "@app/models";
import { Missing } from "../models/user";

export class Store<T extends User> {
  private items: Map<string, T> = new Map();
  config?: Config;
  owner?: Missing;

  add(user: T, role: Role): string {
    return path.join(user.id, String(role));
  }

  render() {
    return React.createElement("div");
  }
}
