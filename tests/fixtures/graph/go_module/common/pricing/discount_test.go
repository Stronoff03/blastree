package pricing_test

import (
	"testing"

	"example.com/shop/pricing"
)

func TestApplyDiscount(t *testing.T) {
	_ = pricing.ApplyDiscount(100)
}
