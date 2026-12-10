export class Pending {
  value: number = ;
}

export function settle(item: Pending): number {
  return item.value;
}
