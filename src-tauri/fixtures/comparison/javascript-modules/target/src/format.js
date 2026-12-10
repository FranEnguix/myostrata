export function formatMoney(value, currency = "USD") {
  const amount = Number(value);
  if (!Number.isFinite(amount)) {
    throw new RangeError("an amount must be a finite number");
  }
  const fixed = amount.toFixed(2);
  return currency === "USD" ? `$${fixed}` : `${fixed} ${currency}`;
}

export function noun(count) {
  return count === 1 ? "item" : "items";
}
