import * as T from "./types";

export interface Cart {
  orders: T.Order[];
  owner: T.Customer;
}

export function emptyCart(owner: T.Customer): Cart {
  return { orders: [], owner };
}
