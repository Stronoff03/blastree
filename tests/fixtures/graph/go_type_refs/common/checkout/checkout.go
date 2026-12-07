package checkout

import "example.com/shop/pricing"

func Checkout(q pricing.Quote) float64 {
	return pricing.Discounted(q)
}
