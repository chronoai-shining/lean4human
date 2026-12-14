import { Agent } from 'node:http'
import { connect } from 'node:net'
import { fileURLToPath } from 'node:url'
import { defineConfig } from 'vite'
import react from '@vitejs/plugin-react'

const root = (path: string) => fileURLToPath(new URL(path, import.meta.url))
const repo = process.env.SOURCE_REPOSITORY || 'the-omega-institute/lean4human'
const sourceUrl = 'https://github.com/' + repo

// Vite shares the Agent between HTTP and WS. Never retry after handing it a socket.
export function apiProxy(ports: number[]) {
  const agent = new Agent({ keepAlive: false })
  let next = 0
  agent.createConnection = (_, done) => {
    const first = next
    next = (next + 1) % ports.length
    function dial(offset: number) {
      const socket = connect(ports[(first + offset) % ports.length], '127.0.0.1')
      function failed(error: Error) {
        if (offset + 1 === ports.length) done!(error, socket)
        else dial(offset + 1)
      }
      socket.once('error', failed)
      socket.once('connect', () => {
        socket.off('error', failed)
        done!(null, socket)
      })
    }
    dial(0)
    return undefined
  }
  return { target: `http://127.0.0.1:${ports[0]}`, ws: true, agent }
}

const ports = (process.env.L4H_API_PORTS ?? process.env.PORT ?? '3001').split(',').map(Number)

export default defineConfig({
  define: { 'import.meta.env.VITE_SOURCE_URL': JSON.stringify(sourceUrl) },
  plugins: [react()],
  build: {
    rolldownOptions: {
      output: {
        codeSplitting: {
          groups: [
            { name: 'vendor-react', test: /node_modules[\\/](react|react-dom|scheduler)[\\/]/ },
            { name: 'assistant-zod', test: /node_modules[\\/]zod[\\/]/ },
          ],
        },
      },
    },
  },
  server: {
    fs: { allow: [root('./'), root('../locales.json')] },
    proxy: { '/api': apiProxy(ports) },
  },
})
