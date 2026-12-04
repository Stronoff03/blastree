import express from "express";
import { applyPromo } from "./promo";

const app = express();

export function checkoutHandler(req: { total: number }): number {
  return applyPromo(req.total);
}

app.post("/checkout", checkoutHandler);