import { label } from "./lib/format";

test("label", () => {
  expect(label(1)).toBe("1.00");
});
