import { calculateTax } from "../src/tax";

test("tax", () => {
  expect(calculateTax(100)).toBe(20);
});