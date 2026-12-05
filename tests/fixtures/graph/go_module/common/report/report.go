package report

import (
	"example.com/shop/missing"
	"example.com/shop/pricing"
)

// Legacy still uses the old total.
func Legacy() float64 {
	missing.Do()
	return pricing.LegacyTotal(1)
}
