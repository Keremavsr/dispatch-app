// Live model, effort, and permission switching with mid-turn queueing and back-to-back coalescing.

const LIVE_SLASH_PROVIDERS = new Set(['claude']);

function supportsLivePermission(provider, permission) {
  if (!permission) return false;
  if (provider === 'claude') return true;
  if (provider === 'antigravity') return permission !== 'bypass';
  return false;
}

function isAgentIdleForSwitch(agent) {
  return Boolean(
    agent &&
      !agent.submitting &&
      !agent.inFlight &&
      agent.ready &&
      agent.atPrompt &&
      !agent.answering &&
      !agent.blocked,
  );
}

// Claude Code takes /model and /effort at any time, also while a turn runs (they change the next request). Waiting for
// the agent to go idle made the change look ignored. Only a menu on screen (blocked), keys being typed for a menu
// (answering) or a message being pasted (submitting) must not be typed into.
function canTypeSlashNow(agent) {
  return Boolean(agent && agent.ready && !agent.submitting && !agent.answering && !agent.blocked);
}

function clearPendingSwitches(agent) {
  if (!agent) return;
  if (agent.switchTimer) {
    clearInterval(agent.switchTimer);
    agent.switchTimer = null;
  }
  agent.pendingSwitches = null;
}

/**
 * Apply a setting (`model`, `effort`, or `permission`) live when the CLI supports it,
 * queueing mid-turn switches until the agent is idle and coalescing back-to-back updates.
 */
async function applyAgentSwitch({
  name,
  agent,
  saved,
  field,
  value,
  isCurrentAgent,
  applySlash,
  applyPermission,
  restart,
  notify,
  pollMs = 500,
  maxTries = 1200,
}) {
  if (!agent || saved.stopped) return { mode: 'saved' };
  const provider = saved.template.provider;

  const ensureDrainTimer = () => {
    if (agent.switchTimer) return;
    let tries = 0;
    let draining = false;
    agent.switchTimer = setInterval(async () => {
      if (!isCurrentAgent(name, agent) || saved.stopped || ++tries > maxTries) {
        clearPendingSwitches(agent);
        return;
      }
      if (draining) return;
      const pending = agent.pendingSwitches;
      if (!pending) {
        clearPendingSwitches(agent);
        return;
      }
      const slashNow = LIVE_SLASH_PROVIDERS.has(provider) && canTypeSlashNow(agent);
      const idle = isAgentIdleForSwitch(agent);
      if (!idle && !(slashNow && ('model' in pending || 'effort' in pending))) return;
      const nextField =
        'model' in pending ? 'model' : 'effort' in pending ? 'effort' : 'permission' in pending ? 'permission' : null;
      if (!nextField) {
        clearPendingSwitches(agent);
        return;
      }
      const nextValue = pending[nextField];
      delete pending[nextField];
      if (!('model' in pending) && !('effort' in pending) && !('permission' in pending)) {
        clearPendingSwitches(agent);
      }
      draining = true;
      try {
        if (nextField === 'model' || nextField === 'effort') {
          const slash = nextField === 'model' ? `/model ${nextValue}` : `/effort ${nextValue || 'auto'}`;
          applySlash(agent, slash);
          notify?.('agent-setting-applied', { name, field: nextField, value: nextValue });
        } else if (nextField === 'permission') {
          const ok = await applyPermission(agent, provider, nextValue);
          if (ok) {
            notify?.('agent-setting-applied', { name, field: 'permission', value: nextValue });
          } else if (isCurrentAgent(name, agent)) {
            clearPendingSwitches(agent);
            restart();
          }
        }
      } finally {
        draining = false;
      }
    }, pollMs);
  };

  if (field === 'model' || field === 'effort') {
    if (LIVE_SLASH_PROVIDERS.has(provider)) {
      const slash = field === 'model' ? `/model ${value}` : `/effort ${value || 'auto'}`;
      if (canTypeSlashNow(agent) && !agent.switchTimer) {
        applySlash(agent, slash);
        notify?.('agent-setting-applied', { name, field, value });
        return { mode: 'applied' };
      }
      agent.pendingSwitches = agent.pendingSwitches || {};
      agent.pendingSwitches[field] = value;
      ensureDrainTimer();
      return { mode: 'queued' };
    }
    return restart();
  }

  if (field === 'permission') {
    if (supportsLivePermission(provider, value)) {
      const agyReady = provider !== 'antigravity' || ['idle', 'busy'].includes(agent.screenState);
      if (isAgentIdleForSwitch(agent) && agyReady && !agent.switchTimer) {
        if (await applyPermission(agent, provider, value)) {
          notify?.('agent-setting-applied', { name, field, value });
          return { mode: 'applied' };
        }
        if (!isCurrentAgent(name, agent)) return { mode: 'saved' };
        return restart();
      }
      agent.pendingSwitches = agent.pendingSwitches || {};
      agent.pendingSwitches.permission = value;
      ensureDrainTimer();
      return { mode: 'queued' };
    }
    return restart();
  }

  return restart();
}

module.exports = {
  LIVE_SLASH_PROVIDERS,
  supportsLivePermission,
  isAgentIdleForSwitch,
  canTypeSlashNow,
  clearPendingSwitches,
  applyAgentSwitch,
};
