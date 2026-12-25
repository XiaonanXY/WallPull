import { Component, StrictMode } from 'react'
import { createRoot } from 'react-dom/client'
import 'misans/lib/Normal/MiSansVF.min.css'
import './index.css'
import './components.css'
import App from './App.jsx'
import { MotionIconConfig } from 'lucide-react-motion'
import { I18nProvider } from './i18n/index.jsx'

class AppErrorBoundary extends Component {
  constructor(props) {
    super(props)
    this.state = { error: null }
  }

  static getDerivedStateFromError(error) {
    return { error }
  }

  render() {
    if (this.state.error) {
      return (
        <div className="flex h-screen w-screen flex-col items-center justify-center gap-4 bg-base-100 p-6 text-center text-base-content">
          <h1 className="text-lg font-semibold">界面渲染遇到异常</h1>
          <p className="max-w-md text-sm text-base-content/65">
            {String(this.state.error?.message || this.state.error)}
          </p>
          <button
            type="button"
            className="btn btn-primary btn-sm"
            onClick={() => globalThis.location.reload()}
          >
            重新加载界面
          </button>
        </div>
      )
    }
    return this.props.children
  }
}

createRoot(document.getElementById('root')).render(
  <StrictMode>
    <AppErrorBoundary>
      <MotionIconConfig mode="signature" duration={0.48} reducedMotion="system">
        <I18nProvider>
          <App />
        </I18nProvider>
      </MotionIconConfig>
    </AppErrorBoundary>
  </StrictMode>,
)
