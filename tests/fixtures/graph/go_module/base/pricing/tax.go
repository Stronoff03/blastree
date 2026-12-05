package pricing

// CalculateTax adds the sales tax.
func CalculateTax(amount float64) float64 {
	return amount * (1 + 0.18) * defaultRate()
}
