package pricing

import "testing"

func TestCalculateTax(t *testing.T) {
	if CalculateTax(100) <= 100 {
		t.Fatal("no tax")
	}
}
