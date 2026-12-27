$ErrorActionPreference = 'Stop'
. "$PSScriptRoot/android-pair-manifest.ps1"
$fixture = @"
<manifest xmlns:android="http://schemas.android.com/apk/res/android">
  <application>
    <activity android:name=".OtherActivity" android:launchMode="standard" />
    <activity android:name=".MainActivity" android:launchMode="singleTop">
      <intent-filter><action android:name="android.intent.action.MAIN" /></intent-filter>
    </activity>
  </application>
</manifest>
"@
$first = Set-PairingManifest $fixture
$again = Set-PairingManifest $first.Replace('singleTask','standard')
if ($first -cne $again) { throw 'Rebuilding must repair launch mode without duplicating filters' }
$activities = ([xml]$again).manifest.application.activity
if ($activities[0].launchMode -ne 'standard' -or $activities[1].launchMode -ne 'singleTask') { throw 'Wrong launch mode' }
$view = $activities[1].'intent-filter'[1]
if ($view.action.name -ne 'android.intent.action.VIEW' -or $view.data.scheme -ne 'ampverse' -or
    $view.category.name -notcontains 'android.intent.category.DEFAULT' -or
    $view.category.name -notcontains 'android.intent.category.BROWSABLE') { throw 'Invalid QR filter' }
$share = $activities[1].'intent-filter'[2]
if ($share.action.name -ne 'android.intent.action.SEND' -or $share.data.mimeType -ne 'text/plain') { throw 'Invalid share filter' }
'Android pairing manifest fixture passed'
