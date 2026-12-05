package client

import (
	"fmt"
	"net/http"
)

// Options configures a Client.
type Options struct {
	Timeout int    `json:"timeout"`
	Retries int    `json:"retries"`
	Name    string `json:"name"`
	debug   bool
}

type Doer interface {
	Do(req *http.Request) error
}

type sealed interface {
	Run()
	seal()
}

type Client struct {
	opts Options
}

func New(opts Options, name string) *Client {
	return &Client{opts: opts}
}

func (c *Client) Get(url string, timeout int) error {
	if c.opts.Timeout > 0 {
		return nil
	}
	return fmt.Errorf("no timeout for %s", url)
}

func (c *Client) Close() {}

func Rename(value string) string {
	return value + "!"
}

func Format(a int,b int)int{
return a+b
}

func cleanup() {}
