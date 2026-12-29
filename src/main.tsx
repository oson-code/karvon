import { QueryClientProvider } from '@tanstack/react-query'
import { StrictMode } from 'react'
import { createRoot } from 'react-dom/client'
import { HashRouter } from 'react-router-dom'
import Live from '~providers/live'
import Theme from '~providers/theme'
import Router from '~router'
import { startI18n } from '~services/i18n'
import { queryClient } from '~services/query'
import './index.css'

const root = document.getElementById('root')
if (!root) throw new Error('index.html has no #root element')

await startI18n()

createRoot(root).render(
  <StrictMode>
    <QueryClientProvider client={queryClient}>
      <HashRouter>
        <Theme>
          <Live>
            <Router />
          </Live>
        </Theme>
      </HashRouter>
    </QueryClientProvider>
  </StrictMode>,
)
