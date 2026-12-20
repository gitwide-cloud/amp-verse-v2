<script lang="ts">
  // Dev-only preview of screens with made-up data. Not linked from the app.
  import Library from '../../../screens/Library.svelte'
  import { fixture } from './fixtures'
</script>

<div class="row"><Library source={fixture} /></div>

<style>.row { display: flex; flex-wrap: wrap; min-height: 100vh; }</style>
