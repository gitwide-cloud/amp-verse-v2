# Android must reuse the running Tauri activity so the plugin receives onNewIntent.
function Set-PairingManifest([xml]$Document) {
    $ns = 'http://schemas.android.com/apk/res/android'
    $names = [System.Xml.XmlNamespaceManager]::new($Document.NameTable)
    $names.AddNamespace('android', $ns)
    $mainActivity = $Document.SelectSingleNode('/manifest/application/activity[intent-filter/action[@android:name="android.intent.action.MAIN"]]', $names)
    if (!$mainActivity) { throw "Main Android activity missing" }
    [void]$mainActivity.SetAttribute('launchMode', $ns, 'singleTask')
    if (!$mainActivity.SelectSingleNode('intent-filter/data[@android:scheme="ampverse"]', $names)) {
        $pairFilter = $mainActivity.AppendChild($Document.CreateElement('intent-filter'))
        foreach ($part in @(
            @('action','name','android.intent.action.VIEW'),
            @('category','name','android.intent.category.DEFAULT'),
            @('category','name','android.intent.category.BROWSABLE'),
            @('data','scheme','ampverse')
        )) {
            $element = $pairFilter.AppendChild($Document.CreateElement($part[0]))
            [void]$element.SetAttribute($part[1],$ns,$part[2])
        }
    }
    if (!$mainActivity.SelectSingleNode('intent-filter/action[@android:name="android.intent.action.SEND"]', $names)) {
        $share = $mainActivity.AppendChild($Document.CreateElement('intent-filter'))
        foreach ($part in @(
            @('action','name','android.intent.action.SEND'),
            @('category','name','android.intent.category.DEFAULT'),
            @('data','mimeType','text/plain')
        )) {
            $element = $share.AppendChild($Document.CreateElement($part[0]))
            [void]$element.SetAttribute($part[1],$ns,$part[2])
        }
    }
    return $Document.OuterXml
}
