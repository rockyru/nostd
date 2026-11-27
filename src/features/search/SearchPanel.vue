<script setup lang="ts">
import { computed } from 'vue';
import { useWorkspaceStore } from '../../stores/workspace';

const store = useWorkspaceStore();

function onSubmit(): void {
  void store.runSearch();
}

const multiRoot = computed(() => (store.activeGroup?.repos.length ?? 0) > 1);

function toggleAllRepos(): void {
  store.searchAllRepos = !store.searchAllRepos;
  if (store.searchQuery.trim()) {
    void store.runSearch();
  }
}

function toggleCase(): void {
  store.searchCaseSensitive = !store.searchCaseSensitive;
  if (store.searchQuery.trim()) {
    void store.runSearch();
  }
}
</script>

<template>
  <aside class="panel">
    <div class="panel-header">
      <span>SEARCH</span>
      <span v-if="store.searchEngine" class="meta-pill">{{ store.searchEngine }}</span>
    </div>

    <form class="search-form" @submit.prevent="onSubmit">
      <div class="input-row">
        <input
          v-model="store.searchQuery"
          type="text"
          class="text-input"
          placeholder="Search files..."
          :disabled="!store.workspace"
        />
        <button
          type="button"
          class="toggle-btn"
          :class="{ active: store.searchCaseSensitive }"
          title="Match Case"
          @click="toggleCase"
        >
          Aa
        </button>
        <button
          v-if="multiRoot"
          type="button"
          class="toggle-btn"
          :class="{ active: store.searchAllRepos }"
          :title="store.searchAllRepos ? 'Searching all repositories' : 'Searching the focused repository'"
          data-testid="search-all-repos"
          @click="toggleAllRepos"
        >
          All
        </button>
      </div>
      <button
        type="submit"
        class="action-btn"
        :disabled="!store.workspace || store.searchLoading"
      >
        {{ store.searchLoading ? 'Searching...' : 'Search' }}
      </button>
    </form>

    <div v-if="store.searchResults.length > 0" class="results-meta">
      <span>{{ store.searchResults.length }} match{{ store.searchResults.length === 1 ? '' : 'es' }}</span>
      <span v-if="store.searchTruncated" class="warn">truncated</span>
    </div>

    <div class="results-list">
      <div v-if="!store.workspace" class="empty">Open a workspace to search files.</div>
      <div
        v-else-if="store.searchQuery.trim() && !store.searchLoading && store.searchResults.length === 0"
        class="empty"
      >
        No matches found.
      </div>
      <button
        v-for="(match, idx) in store.searchResults"
        :key="`${match.relativePath}:${match.lineNumber}:${match.column}:${idx}`"
        type="button"
        class="match-row"
        @click="store.openSearchMatch(match)"
      >
        <div class="match-path">
          <span v-if="match.repoName" class="repo-tag">{{ match.repoName }}</span>
          <span>{{ match.relativePath }}</span>
          <span class="line-num">:{{ match.lineNumber }}</span>
        </div>
        <div class="match-line">{{ match.lineText }}</div>
      </button>
    </div>
  </aside>
</template>

<style scoped>
.panel {
  display: flex;
  flex-direction: column;
  width: 248px;
  min-width: 180px;
  border-right: 1px solid var(--border-subtle);
  background: var(--bg-sidebar);
  overflow: hidden;
}

.panel-header {
  display: flex;
  align-items: center;
  justify-content: space-between;
  padding: 8px 10px;
  border-bottom: 1px solid var(--border-subtle);
  font-size: 11px;
  font-weight: 600;
  letter-spacing: 0.04em;
  color: var(--text-muted);
}

.repo-tag {
  margin-right: 4px;
  padding: 0 4px;
  border-radius: 3px;
  background: var(--bg-elevated);
  color: var(--text-secondary);
  font-size: 10px;
}

.meta-pill {
  font-size: 10px;
  font-weight: 500;
  padding: 0 5px;
  border: 1px solid var(--border-subtle);
  border-radius: 3px;
  color: var(--text-secondary);
}

.search-form {
  display: flex;
  flex-direction: column;
  gap: 6px;
  padding: 8px 10px;
  border-bottom: 1px solid var(--border-subtle);
}

.input-row {
  display: flex;
  gap: 4px;
}

.text-input {
  flex: 1;
  min-width: 0;
  padding: 4px 7px;
  border: 1px solid var(--border-subtle);
  border-radius: 4px;
  background: var(--bg-canvas);
  font-size: 12px;
}

.toggle-btn {
  padding: 3px 6px;
  border: 1px solid var(--border-subtle);
  border-radius: 4px;
  background: var(--bg-elevated);
  font-size: 11px;
  cursor: pointer;
}

.toggle-btn.active {
  background: var(--accent-muted);
  border-color: transparent;
  color: var(--text-primary);
}

.action-btn {
  padding: 4px 8px;
  border: 1px solid var(--border-subtle);
  border-radius: 4px;
  background: var(--bg-elevated);
  font-size: 11px;
  cursor: pointer;
}

.action-btn:hover:not(:disabled) {
  background: var(--bg-hover);
  border-color: var(--border-strong);
}

.action-btn:disabled {
  opacity: 0.45;
  cursor: default;
}

.results-meta {
  display: flex;
  justify-content: space-between;
  padding: 4px 10px;
  font-size: 11px;
  color: var(--text-muted);
  border-bottom: 1px solid var(--border-subtle);
}

.warn {
  color: var(--warn);
}

.results-list {
  flex: 1;
  overflow-y: auto;
  padding: 4px 0;
}

.empty {
  padding: 12px;
  font-size: 12px;
  color: var(--text-muted);
}

.match-row {
  display: flex;
  flex-direction: column;
  gap: 2px;
  width: 100%;
  border: 0;
  background: transparent;
  padding: 5px 10px;
  text-align: left;
  cursor: pointer;
  border-bottom: 1px solid var(--border-subtle);
}

.match-row:hover {
  background: var(--bg-hover);
}

.match-path {
  display: flex;
  justify-content: space-between;
  font-size: 11px;
  color: var(--text-primary);
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.line-num {
  color: var(--accent);
  font-family: var(--font-mono);
}

.match-line {
  font-family: var(--font-mono);
  font-size: 11px;
  color: var(--text-secondary);
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}
</style>
