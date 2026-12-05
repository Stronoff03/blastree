package pricing

// ApplyDiscount applies the standard discount after tax.
func ApplyDiscount(amount float64) float64 {
	return CalculateTax(amount) * 0.9
}
