package report

import . "example.com/shop/pricing"

// Summary reports the tax of a sample order.
func Summary() float64 {
	return CalculateTax(2)
}
