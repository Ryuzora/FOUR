# FOUR Plugin: Native Windows Screen Color Picker (PowerShell + .NET)
# Left-click any pixel on screen to copy #RRGGBB; Right-click or Esc cancels.

Add-Type -AssemblyName System.Windows.Forms
Add-Type -AssemblyName System.Drawing

$bounds = [System.Windows.Forms.SystemInformation]::VirtualScreen
$form = New-Object System.Windows.Forms.Form
$form.FormBorderStyle = 'None'
$form.StartPosition = 'Manual'
$form.Bounds = $bounds
$form.TopMost = $true
$form.Opacity = 0.01
$form.BackColor = [System.Drawing.Color]::Black
$form.Cursor = [System.Windows.Forms.Cursors]::Cross
$form.ShowInTaskbar = $false

$script:picked = $null

$form.Add_MouseDown({
    param($sender, $e)
    if ($e.Button -eq [System.Windows.Forms.MouseButtons]::Left) {
        $pt = [System.Windows.Forms.Cursor]::Position
        $form.Hide()
        Start-Sleep -Milliseconds 25
        $bmp = New-Object System.Drawing.Bitmap(1, 1)
        $g = [System.Drawing.Graphics]::FromImage($bmp)
        $g.CopyFromScreen($pt.X, $pt.Y, 0, 0, (New-Object System.Drawing.Size(1, 1)))
        $c = $bmp.GetPixel(0, 0)
        $g.Dispose()
        $bmp.Dispose()
        $script:picked = $c
    }
    $form.Close()
})

$form.Add_KeyDown({
    param($sender, $e)
    if ($e.KeyCode -eq [System.Windows.Forms.Keys]::Escape) {
        $form.Close()
    }
})

[void]$form.ShowDialog()
$form.Dispose()

if ($null -ne $script:picked) {
    $hex = "#{0:X2}{1:X2}{2:X2}" -f $script:picked.R, $script:picked.G, $script:picked.B
    $rgb = "rgb($($script:picked.R), $($script:picked.G), $($script:picked.B))"
    $resp = @{
        type  = "copy"
        value = $hex
        toast = "Picked $hex · $rgb — copied to clipboard!"
        hide  = $false
    } | ConvertTo-Json -Compress
    Write-Output $resp
}
