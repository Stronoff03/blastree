// Package shop is the public API of the module.
package shop

import "example.com/shop/pricing"

// Quote returns the price of an order.
func Quote(amount float64) float64 {
	return pricing.ApplyDiscount(amount)
}
