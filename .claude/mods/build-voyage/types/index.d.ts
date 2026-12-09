export type Check = { command: string; result: 'pass' | 'fail' | 'unknown' }

export type Build = {
  issue: string
  phase: string
  isBlocked: boolean
  isPaused: boolean
  /** The build finished: its checks passed and its pull request is open. */
  isDone: boolean
  checks: Check[]
  /** Minutes left of the 72 hours, or null while the clock is stopped. */
  minutesLeft: number | null
  refusals: number
  pr: string
}

/** A /build that has not yet changed the state file. */
export type Launch = {
  /** The issue number from its arguments, or ''. */
  issue: string
  /** The state file's text when it ran. */
  state: string
}

/** State text found at session start; no reopen until it changes or /build runs. */
export type Stale = string

export type Agent = {
  id: string
  parentId?: string
  description: string
  model: string
  isRunning: boolean
  tokens: number
}

/** One /build's clock and tallies; figures freeze once isOpen is false. */
export type Run = {
  startedMs: number
  elapsedMs: number
  isOpen: boolean
  /** Main session's model at /build. */
  mainModel: string
  mainTokens: number
  agents: Agent[]
}

declare module 'claude-code' {
  interface PluginState {
    'build-voyage': {
      voyage: Shaped<Build | null>
      launch: Shaped<Launch | null>
      stale: Shaped<Stale | null>
      run: Shaped<Run | null>
    }
  }
}
