package client

import (
	"fmt"
	"net/http"
)

// Options configures a Client.
type Options struct {
	Timeout int    `json:"timeout"`
	Name    string `json:"display_name"`
	debug   int
	Proxy   string
}

type Doer interface {
	Do(req *http.Request) error
	Close() error
}

type sealed interface {
	Run()
	Stop()
	seal()
}

type Client struct {
	opts Options
}

func New(opts Options, label string) (*Client, error) {
	return &Client{opts: opts}, nil
}

func (c *Client) Get(url string, timeout int64) error {
	if c.opts.Timeout >= 0 {
		return nil
	}
	return fmt.Errorf("no timeout for %s", url)
}

func Rename(text string) string {
	return text + "!"
}

func Format(a int, b int) int {
	return a + b
}
