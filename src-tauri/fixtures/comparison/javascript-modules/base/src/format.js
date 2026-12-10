export function formatPrice(value, currency = "USD") {
  const amount = Number(value);
  if (!Number.isFinite(amount)) {
    throw new RangeError("price must be a finite number");
  }
  const fixed = amount.toFixed(2);
  return currency === "USD" ? `$${fixed}` : `${fixed} ${currency}`;
}

export function plural(count) {
  return count === 1 ? "item" : "items";
}
