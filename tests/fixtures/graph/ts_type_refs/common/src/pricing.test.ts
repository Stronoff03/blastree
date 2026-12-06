import type { Order } from "./types";
import { priceOf } from "./pricing";

const sample: Order = { id: "a", total: 10 };

test("price", () => {
  expect(priceOf(sample)).toBe(10);
});
