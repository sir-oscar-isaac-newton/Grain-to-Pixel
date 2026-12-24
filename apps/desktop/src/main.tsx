import { StrictMode } from 'react';
import { createRoot } from 'react-dom/client';
import { App } from './App';
import { ErrorBoundary } from './shared/errors/ErrorBoundary';
import { installGlobalErrorHandlers } from './shared/errors/globalHandlers';
import './shared/i18n';
import { applySavedStyle } from './shared/styles/style';
import './shared/styles/tokens.css';
import './shared/styles/base.css';
import './shared/styles/forced-colors.css';

installGlobalErrorHandlers();

const root = document.getElementById('root');
if (root) {
  // The saved style goes on first, so the wrong colours do not flash.
  void applySavedStyle().finally(() => {
    createRoot(root).render(
      <StrictMode>
        <ErrorBoundary>
          <App />
        </ErrorBoundary>
      </StrictMode>,
    );
  });
}
