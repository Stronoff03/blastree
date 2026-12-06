import { priceOf } from "./pricing";

export function checkout(input: { total: number; id: string }) {
  return priceOf(input);
}
