export class Pending {
  value: number = 1;
}

export function settle(item: Pending): number {
  return item.value;
}
