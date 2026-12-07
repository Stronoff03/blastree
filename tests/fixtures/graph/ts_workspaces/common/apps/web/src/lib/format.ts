import { formatMoney, roundMoney } from "@acme/core/money";

export function label(value: number): string {
  return formatMoney(roundMoney(value));
}
