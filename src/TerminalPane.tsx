import { useEffect, useRef, useState } from 'react'
import { Terminal } from '@xterm/xterm'
import { FitAddon } from '@xterm/addon-fit'
import '@xterm/xterm/css/xterm.css'
import { closeTerminal, errorMessage, openWebLink, readTerminal, resizeTerminal, startTerminal, writeTerminal } from './api'

export default function TerminalPane({ projectId, label, visible, focus }: {
  projectId: string; label: string; visible: boolean; focus: boolean
}) {
  const host = useRef<HTMLDivElement>(null)
  const emulator = useRef<Terminal>(null)
  const [status, setStatus] = useState('Starting terminal…')

  useEffect(() => {
    const element = host.current!
    const style = getComputedStyle(element)
    const terminal = new Terminal({
      fontFamily: style.fontFamily, fontSize: 13, cursorBlink: true, scrollback: 5000,
      theme: {
        background: style.backgroundColor, foreground: style.color,
        cursor: style.getPropertyValue('--accent').trim(),
      },
      linkHandler: { activate: (_, url) => { void openWebLink(url).catch(value => setStatus(errorMessage(value))) } },
    })
    emulator.current = terminal
    const fit = new FitAddon()
    terminal.loadAddon(fit)
    terminal.open(element)
    const fitToPane = () => { if (element.clientWidth && element.clientHeight) fit.fit() }
    fitToPane()
    const observer = new ResizeObserver(fitToPane)
    observer.observe(element)

    let disposed = false
    let ended = false
    let writes = Promise.resolve()
    let resize = Promise.resolve()
    const started = startTerminal(projectId, terminal.cols, terminal.rows)
    const stop = () => {
      if (ended) return
      ended = true
      terminal.options.disableStdin = true
      void started.then(closeTerminal).catch(() => undefined)
    }

    const encoder = new TextEncoder()
    const send = (data: Uint8Array) => {
      writes = writes.then(async () => {
        const id = await started
        if (ended) return
        await writeTerminal(id, data)
      }).catch(value => { if (!ended) setStatus(errorMessage(value)) })
    }
    terminal.onData(data => send(encoder.encode(data)))
    terminal.onBinary(data => send(Uint8Array.from(data, char => char.charCodeAt(0))))
    terminal.onResize(({ cols, rows }) => {
      resize = resize.then(async () => {
        const id = await started
        if (!ended) await resizeTerminal(id, cols, rows)
      }).catch(value => { if (!ended) setStatus(errorMessage(value)) })
    })

    void started.then(async id => {
      if (disposed) return
      setStatus('')
      while (!disposed) {
        const data = await readTerminal(id)
        if (disposed || !data.byteLength) break
        // Wait for xterm to parse each chunk before accepting more output from the PTY.
        await new Promise<void>(resolve => terminal.write(new Uint8Array(data), resolve))
      }
      if (!disposed) setStatus('Terminal session ended.')
    }).catch(value => { if (!disposed) setStatus(errorMessage(value)) }).finally(stop)

    return () => {
      disposed = true
      stop()
      observer.disconnect()
      emulator.current = null
      terminal.dispose()
    }
  }, [projectId])

  useEffect(() => {
    if (focus) {
      const frame = requestAnimationFrame(() => emulator.current?.focus())
      return () => cancelAnimationFrame(frame)
    }
  }, [focus])

  return <section className="terminal-pane" aria-label={label} hidden={!visible}>
    <div ref={host} className="terminal-screen"/>
    {status && <div className="terminal-status" role="status">{status}</div>}
  </section>
}
