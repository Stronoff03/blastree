'use strict'
const path = require('path')
const {
    readFile
} = require('fs/promises')
const Router = require('./router')

const PORT = process.env.PORT || 8080
const STATIC_DIR = path.join(
    __dirname,
    'public'
)

const router = new Router()
router.get('/health', (req, res) => {
    res.end('ok')
})

function contentType(file) {
    switch (path.extname(file)) {
        case '.html':
            return 'text/html'
        case '.css':
            return 'text/css'
        case '.js':
            return 'application/javascript'
        default:
            return 'application/octet-stream'
    }
}

async function serveStatic(req, res) {
    const file = path.join(
        STATIC_DIR,
        path
            .normalize(req.url)
            .replace(
                /^(\.\.[\/\\])+/,
                ''
            )
    )
    try {
        const body =
            await readFile(file)
        res.writeHead(200, {
            'Content-Type':
                contentType(file),
            'Cache-Control':
                'max-age=3600'
        })
        res.end(body)
    } catch (err) {
        if (err.code === 'ENOENT') {
            res.writeHead(404)
            res.end('not found')
        } else {
            res.writeHead(500)
            res.end(String(err))
        }
    }
}

class RateLimiter {
    #hits = new Map()
    constructor(
        limit = 100,
        windowMs = 60 * 1000
    ) {
        this.limit = limit
        this.windowMs = windowMs
    }
    allow(key) {
        const now = Date.now(),
            entry = this.#hits.get(
                key
            ) || {count: 0, start: now}
        if (
            now - entry.start >
            this.windowMs
        ) {
            entry.count = 0
            entry.start = now
        }
        entry.count++
        this.#hits.set(key, entry)
        return entry.count <= this.limit
    }
    get size() {
        return this.#hits.size
    }
    static fromEnv() {
        return new RateLimiter(
            Number(
                process.env.RATE_LIMIT
            ) || 100
        )
    }
}

function* chunks(list, size) {
    for (
        let i = 0;
        i < list.length;
        i += size
    )
        yield list.slice(i, i + size)
}

const limiter = RateLimiter.fromEnv()
const handler = function (req, res) {
    if (
        !limiter.allow(
            req.socket.remoteAddress
        )
    )
        return void (
            res.writeHead(429),
            res.end()
        )
    if (
        typeof req.url !== 'string' ||
        !('method' in req)
    )
        return res.end()
    return (
        router.handle(req, res) ||
        serveStatic(req, res)
    )
}

;(function start() {
    require('http')
        .createServer(handler)
        .listen(PORT, () =>
            console.log(
                'listening on ' + PORT
            )
        )
})()

module.exports = {
    handler,
    contentType,
    chunks,
    RateLimiter
}
