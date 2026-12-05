package consts

type Level int

const (
	Debug Level = iota // most verbose
	Info
	Warn // something odd
	Error
)

const (
	KB = 1 << (10 * (iota + 1))
	MB
	GB
)

const Mask = 0x1F
const Perm = 0o755
const Bits = 0b1010
const Big = 1e6
const Small = 2.5e-3
const Wave = 123i
const Sep = '\t'

var (
	Name   = "consts"
	Banner = `multi
line`
	limits = [3]int{1, 2, 3}
)

var Matrix = [][]int{[]int{1, 0}, []int{0, 1}}

var Lookup = map[string][]Level{
	"low":  []Level{Debug, Info},
	"high": []Level{Warn, Error},
}

func (l Level) String() string {
	names := [...]string{"debug", "info", "warn", "error"}
	if int(l) < len(names) {
		return names[l]
	}
	return "unknown"
}

func Scale(x, y float64) float64 { return x*y + (x / y) }

func Ceil(n, d int) int { return (n + d - 1) / d }

func Window(s []int, i int) []int { return s[i:len(s)] }

func Labels() (out []string) {
	for l := Debug; l <= Error; l++ {
		out = append(out, l.String())
	}
	return
}
