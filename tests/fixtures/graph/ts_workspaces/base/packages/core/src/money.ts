export function formatMoney(value: number): string {
  return value.toFixed(2);
}

export function roundMoney(value: number): number {
  return Math.round(value * 100) / 100;
}
