param([string]$Root = (Split-Path -Parent $PSScriptRoot), [switch]$SelfTest, [string]$PreviewPath)
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName PresentationFramework, PresentationCore, WindowsBase, System.Windows.Forms
$xaml = @'
<Window xmlns="http://schemas.microsoft.com/winfx/2006/xaml/presentation"
 xmlns:x="http://schemas.microsoft.com/winfx/2006/xaml" Title="ZwynLarp · GTA VI Launcher"
 Width="1040" Height="690" MinWidth="790" MinHeight="535"
 WindowStartupLocation="CenterScreen" Background="#140E1C" Foreground="#FFF3F8"
 FontFamily="Segoe UI" FontSize="14" UseLayoutRounding="True">
 <Window.Resources>
  <Style TargetType="TextBlock"><Setter Property="Foreground" Value="#FFF3F8"/></Style>
  <Style x:Key="Muted" TargetType="TextBlock"><Setter Property="Foreground" Value="#CBB9CE"/><Setter Property="FontSize" Value="12"/><Setter Property="TextWrapping" Value="Wrap"/></Style>
  <Style x:Key="Heading" TargetType="TextBlock"><Setter Property="FontSize" Value="25"/><Setter Property="FontWeight" Value="SemiBold"/></Style>
  <Style TargetType="Button">
   <Setter Property="Padding" Value="14,8"/><Setter Property="Foreground" Value="#FFF3F8"/><Setter Property="Background" Value="#36233C"/><Setter Property="BorderBrush" Value="#634363"/><Setter Property="Cursor" Value="Hand"/>
   <Setter Property="Template"><Setter.Value><ControlTemplate TargetType="Button">
    <Border x:Name="box" Background="{TemplateBinding Background}" BorderBrush="{TemplateBinding BorderBrush}" BorderThickness="1" CornerRadius="7" Padding="{TemplateBinding Padding}">
     <ContentPresenter HorizontalAlignment="Center" VerticalAlignment="Center"/>
    </Border>
    <ControlTemplate.Triggers>
     <Trigger Property="IsMouseOver" Value="True"><Setter TargetName="box" Property="Opacity" Value=".83"/></Trigger>
     <Trigger Property="IsKeyboardFocused" Value="True"><Setter TargetName="box" Property="BorderBrush" Value="#9FECD9"/></Trigger>
     <Trigger Property="IsEnabled" Value="False"><Setter TargetName="box" Property="Opacity" Value=".45"/></Trigger>
    </ControlTemplate.Triggers>
   </ControlTemplate></Setter.Value></Setter>
  </Style>
  <Style TargetType="ComboBoxItem">
   <Setter Property="Foreground" Value="#FFF3F8"/><Setter Property="Padding" Value="9,5"/>
   <Setter Property="Template"><Setter.Value><ControlTemplate TargetType="ComboBoxItem">
    <Border x:Name="itemBorder" Background="#352740" Padding="{TemplateBinding Padding}">
     <ContentPresenter/>
    </Border>
    <ControlTemplate.Triggers>
     <Trigger Property="IsHighlighted" Value="True"><Setter TargetName="itemBorder" Property="Background" Value="#573858"/></Trigger>
     <Trigger Property="IsSelected" Value="True"><Setter Property="Foreground" Value="#9FECD9"/></Trigger>
    </ControlTemplate.Triggers>
   </ControlTemplate></Setter.Value></Setter>
  </Style>
  <Style TargetType="ComboBox">
   <Setter Property="Foreground" Value="#FFF3F8"/>
   <Setter Property="Template"><Setter.Value><ControlTemplate TargetType="ComboBox">
    <Grid>
     <ToggleButton x:Name="Opener" Focusable="False" ClickMode="Press" IsChecked="{Binding IsDropDownOpen, RelativeSource={RelativeSource TemplatedParent}, Mode=TwoWay}">
      <ToggleButton.Template><ControlTemplate TargetType="ToggleButton">
       <Border x:Name="outline" BorderThickness="1" BorderBrush="#644568" Background="#352740" CornerRadius="5">
        <TextBlock Text="⌄" Foreground="#CBB9CE" FontSize="15" HorizontalAlignment="Right" VerticalAlignment="Center" Margin="0,0,8,2"/>
       </Border>
       <ControlTemplate.Triggers>
        <Trigger Property="IsMouseOver" Value="True"><Setter TargetName="outline" Property="BorderBrush" Value="#FF91C5"/></Trigger>
       </ControlTemplate.Triggers>
      </ControlTemplate></ToggleButton.Template>
     </ToggleButton>
     <ContentPresenter Content="{TemplateBinding SelectionBoxItem}" ContentTemplate="{TemplateBinding SelectionBoxItemTemplate}"
       IsHitTestVisible="False" VerticalAlignment="Center" TextElement.Foreground="#FFF3F8" Margin="9,5,23,5"/>
     <Popup x:Name="PART_Popup" Placement="Bottom" AllowsTransparency="True" Focusable="False" IsOpen="{TemplateBinding IsDropDownOpen}">
      <Border Background="#352740" BorderBrush="#644568" BorderThickness="1" MinWidth="{Binding ActualWidth, RelativeSource={RelativeSource TemplatedParent}}" MaxHeight="265">
       <ScrollViewer VerticalScrollBarVisibility="Auto"><ItemsPresenter/></ScrollViewer>
      </Border>
     </Popup>
    </Grid>
    <ControlTemplate.Triggers>
     <Trigger Property="IsKeyboardFocusWithin" Value="True"><Setter TargetName="Opener" Property="Opacity" Value=".83"/></Trigger>
    </ControlTemplate.Triggers>
   </ControlTemplate></Setter.Value></Setter>
  </Style>
  <Style TargetType="TabItem">
   <Setter Property="Foreground" Value="#CBB9CE"/>
   <Setter Property="Template"><Setter.Value><ControlTemplate TargetType="TabItem">
    <Border x:Name="line" Margin="0,0,15,0" Padding="12,9" BorderThickness="0,0,0,2" BorderBrush="Transparent" Background="#201529">
     <ContentPresenter ContentSource="Header"/>
    </Border>
    <ControlTemplate.Triggers>
     <Trigger Property="IsSelected" Value="True"><Setter TargetName="line" Property="BorderBrush" Value="#FF91C5"/><Setter Property="Foreground" Value="#FFFFFF"/></Trigger>
     <Trigger Property="IsMouseOver" Value="True"><Setter TargetName="line" Property="Background" Value="#432941"/></Trigger>
    </ControlTemplate.Triggers>
   </ControlTemplate></Setter.Value></Setter>
  </Style>
 </Window.Resources>
 <Grid>
  <Grid.ColumnDefinitions><ColumnDefinition Width="228"/><ColumnDefinition Width="*"/></Grid.ColumnDefinitions>
  <Border Background="#201529" BorderBrush="#44304C" BorderThickness="0,0,1,0">
   <DockPanel>
    <StackPanel DockPanel.Dock="Bottom" Margin="17">
     <Button x:Name="PickFolder" Content="Locate game" Margin="0,0,0,7"/>
     <Button x:Name="OpenLogs" Content="View logs"/>
    </StackPanel>
    <StackPanel>
     <Grid Height="254" ClipToBounds="True">
      <Image x:Name="Cover" Stretch="UniformToFill"/>
      <Rectangle><Rectangle.Fill><LinearGradientBrush StartPoint="0,0" EndPoint="0,1"><GradientStop Color="#08140E1C" Offset="0"/><GradientStop Color="#F0201529" Offset="1"/></LinearGradientBrush></Rectangle.Fill></Rectangle>
      <StackPanel VerticalAlignment="Bottom" Margin="17,0,17,15">
       <TextBlock Text="GRAND THEFT AUTO" FontFamily="Bahnschrift" FontSize="17" FontWeight="Bold"/><TextBlock Text="VI" FontFamily="Bahnschrift" FontSize="70" FontWeight="Bold" Foreground="#FFD09E" LineHeight="66" LineStackingStrategy="BlockLineHeight"/>
       <TextBlock Text="ZwynLarp" Foreground="#9FECD9" FontSize="13" Margin="0,3,0,0"/>
      </StackPanel>
     </Grid>
     <StackPanel Margin="17,13,17,0">
      <TextBlock x:Name="FolderStatus" FontWeight="SemiBold"/>
      <TextBlock x:Name="FolderPath" Style="{StaticResource Muted}" Margin="0,6,0,15"/>
      <Button x:Name="OpenFolder" Content="Open game folder"/>
     </StackPanel>
    </StackPanel>
   </DockPanel>
  </Border>
  <Grid Grid.Column="1" Margin="25,19,25,15">
   <Grid.RowDefinitions><RowDefinition Height="Auto"/><RowDefinition Height="*"/><RowDefinition Height="Auto"/></Grid.RowDefinitions>
   <DockPanel Margin="0,0,0,13">
    <TextBlock Text="Game settings" Style="{StaticResource Heading}"/>
    <TextBlock Text="F9  Performance panel   ·   F10  In-game menu" Style="{StaticResource Muted}" HorizontalAlignment="Right" VerticalAlignment="Center"/>
   </DockPanel>
   <TabControl x:Name="Tabs" Grid.Row="1" Background="#201529" BorderBrush="#49324F" Padding="0">
    <TabItem Header="Graphics">
     <ScrollViewer VerticalScrollBarVisibility="Auto"><StackPanel x:Name="Picture" Margin="16,12,16,16">
      <TextBlock Text="1080p presets" FontWeight="SemiBold" Margin="0,0,0,7"/>
      <WrapPanel Margin="0,0,0,13">
       <Button x:Name="PresetQuality" Content="Quality" Margin="0,0,7,0"/>
       <Button x:Name="PresetBalanced" Content="Balanced" Margin="0,0,7,0"/>
       <Button x:Name="PresetSpeed" Content="Lower load"/>
      </WrapPanel>
     </StackPanel></ScrollViewer>
    </TabItem>
    <TabItem Header="Performance">
     <ScrollViewer VerticalScrollBarVisibility="Auto"><StackPanel x:Name="Performance" Margin="16,12,16,16"/></ScrollViewer>
    </TabItem>
    <TabItem Header="Controls">
     <ScrollViewer VerticalScrollBarVisibility="Auto"><StackPanel x:Name="Controls" Margin="16,12,16,16">
      <Button x:Name="OpenBindings" Content="Open key bindings" HorizontalAlignment="Left" Margin="0,0,0,10"/>
      <TextBlock Text="Switch character · hold Right Arrow and press Q" Style="{StaticResource Muted}" Margin="0,0,0,9"/>
     </StackPanel></ScrollViewer>
    </TabItem>
   </TabControl>
   <DockPanel Grid.Row="2" Margin="0,13,0,0" LastChildFill="True">
    <StackPanel DockPanel.Dock="Right" Orientation="Horizontal" Margin="12,0,0,0">
     <Button x:Name="Reload" Content="Reload" Margin="0,0,7,0"/>
     <Button x:Name="Save" Content="Save" Margin="0,0,7,0"/>
     <Button x:Name="Play" Content="Play" BorderBrush="#FFB8D3" Foreground="#261324" FontWeight="Bold" Padding="24,8"><Button.Background><LinearGradientBrush StartPoint="0,0" EndPoint="1,0"><GradientStop Color="#FFC793" Offset="0"/><GradientStop Color="#FF8DC6" Offset="1"/></LinearGradientBrush></Button.Background></Button>
    </StackPanel>
    <TextBlock x:Name="Status" Style="{StaticResource Muted}" VerticalAlignment="Center"/>
   </DockPanel>
  </Grid>
 </Grid>
</Window>
'@
$reader = [System.Xml.XmlNodeReader]::new([xml]$xaml)
try { $win = [Windows.Markup.XamlReader]::Load($reader) } finally { $reader.Dispose() }
$assets = Join-Path $Root 'assets'
$cover = Join-Path $assets 'bg.jpg'
if (Test-Path -LiteralPath $cover) {
    $bitmap = New-Object Windows.Media.Imaging.BitmapImage
    $bitmap.BeginInit()
    $bitmap.UriSource = [Uri]$cover
    $bitmap.DecodePixelWidth = 600
    $bitmap.CacheOption = 'OnLoad'
    $bitmap.EndInit()
    $win.FindName('Cover').Source = $bitmap
}
$icon = Join-Path $assets 'icon.ico'
if (Test-Path -LiteralPath $icon) { $win.Icon = [Windows.Media.Imaging.BitmapFrame]::Create([Uri]$icon) }

. (Join-Path $PSScriptRoot 'read-options.ps1')
$optsPath = Join-Path $Root 'options.ini'
$picturePath = Join-Path $Root 'data\7952987A\settings.ini'
$consolePath = Join-Path $Root 'launcher.ini'
$gamePath = Join-Path $Root 'game-dir.txt'
$nl = [Environment]::NewLine
$utf8 = New-Object System.Text.UTF8Encoding($false)
$fields = @{}
$original = @{}
$script:loading = $false
$script:directory = $null

function Read-Text($path) {
    if (Test-Path -LiteralPath $path -PathType Leaf) { return [IO.File]::ReadAllText($path) }
    return ''
}
function Write-Text($path, $text) {
    $parent = Split-Path -Parent $path
    [IO.Directory]::CreateDirectory($parent) | Out-Null
    $stage = Join-Path $parent ('.zwyn-' + [guid]::NewGuid().ToString('N'))
    [IO.File]::WriteAllText($stage, $text, $utf8)
    try {
        if ([IO.File]::Exists($path)) {
            $backup = [NullString]::Value
            if ($path -eq $optsPath) {
                $backup = "$path.bak"
                if ([IO.File]::ReadAllText($path) -notmatch '(?m)^[ \t]*[a-z_][a-z0-9_]*[ \t]*=') {
                    $backup = "$path.damaged-" + [guid]::NewGuid().ToString('N')
                }
            }
            [IO.File]::Replace($stage, $path, $backup)
        }
        else { [IO.File]::Move($stage, $path) }
    } finally {
        if ([IO.File]::Exists($stage)) { [IO.File]::Delete($stage) }
    }
}
function Key-Pattern($key) {
    return '(?m)^([ \t]*' + [regex]::Escape($key) + '[ \t]*=[ \t]*)([^;\r\n#]*?)([ \t]*(?:[;#][^\r\n]*)?)(?=\r?$)'
}
function Get-Value($text, $key, $fallback = 'default') {
    $matchesFound = [regex]::Matches($text, (Key-Pattern $key), 'IgnoreCase')
    if ($matchesFound.Count) { return $matchesFound[$matchesFound.Count - 1].Groups[2].Value.Trim() }
    return $fallback
}
function Set-Value($text, $key, $value, $section = '') {
    $pattern = Key-Pattern $key
    if ([regex]::IsMatch($text, $pattern, 'IgnoreCase')) {
        return [regex]::Replace($text, $pattern, { param($m) $m.Groups[1].Value + $value + $m.Groups[3].Value }, 'IgnoreCase')
    }
    $line = "$key = $value$nl"
    if ($section) {
        $header = [regex]::Match($text, '(?m)^[ \t]*\[' + [regex]::Escape($section) + '\][ \t]*\r?\n', 'IgnoreCase')
        if ($header.Success) { return $text.Insert($header.Index + $header.Length, $line) }
        $line = "[$section]$nl$line"
    }
    if (!$text) { return $line }
    return $text.TrimEnd([char]13,[char]10) + $nl + $line
}
function Set-Status($message) { $win.FindName('Status').Text = $message }
function Add-Setting($page, $key, $file, $section, $title, $hint, [System.Collections.IDictionary]$choices) {
    $row = New-Object Windows.Controls.Grid
    $row.Margin = '0,0,0,8'
    $row.Background = '#2B2035'
    foreach ($width in @('1*','178')) {
        $column = New-Object Windows.Controls.ColumnDefinition
        $column.Width = $width
        $row.ColumnDefinitions.Add($column)
    }
    $caption = New-Object Windows.Controls.StackPanel
    $caption.Margin = '13,8,9,8'
    $label = New-Object Windows.Controls.TextBlock
    $label.Text = $title
    $label.FontWeight = 'SemiBold'
    $caption.Children.Add($label) | Out-Null
    if ($hint) {
        $sub = New-Object Windows.Controls.TextBlock
        $sub.Style = $win.FindResource('Muted')
        $sub.Text = $hint
        $caption.Children.Add($sub) | Out-Null
    }
    $row.Children.Add($caption) | Out-Null
    $pick = New-Object Windows.Controls.ComboBox
    $pick.Margin = '0,6,11,6'
    $pick.Padding = '7,3'
    $pick.VerticalAlignment = 'Center'
    $pick.IsTextSearchEnabled = $true
    [Windows.Automation.AutomationProperties]::SetName($pick, $title)
    foreach ($id in $choices.Keys) {
        $item = New-Object Windows.Controls.ComboBoxItem
        $item.Tag = $id
        $item.Content = $choices[$id]
        $pick.Items.Add($item) | Out-Null
    }
    [Windows.Controls.Grid]::SetColumn($pick, 1)
    $row.Children.Add($pick) | Out-Null
    $win.FindName($page).Children.Add($row) | Out-Null
    $pick.Add_SelectionChanged({
        if (!$script:loading) { Set-Status 'Unsaved changes' }
    })
    $fields[$key] = @{ Control = $pick; File = $file; Section = $section }
}
function Set-Choice($key, $value) {
    $pick = $fields[$key].Control
    foreach ($item in $pick.Items) {
        if ($item.Tag -ieq $value) { $pick.SelectedItem = $item; return }
    }
    $item = New-Object Windows.Controls.ComboBoxItem
    $item.Tag = $value
    $item.Content = "$value (current)"
    $pick.Items.Add($item) | Out-Null
    $pick.SelectedItem = $item
}
function Get-Choice($key) { return [string]$fields[$key].Control.SelectedItem.Tag }
function Get-GameDir {
    foreach ($path in @((Read-Text $gamePath).Trim(), (Split-Path -Parent $Root))) {
        if ($path -and (Test-Path -LiteralPath (Join-Path $path 'game_scarlett_master.exe') -PathType Leaf)) { return $path }
    }
}
function Refresh-Folder {
    $script:directory = Get-GameDir
    $win.FindName('FolderStatus').Text = if ($script:directory) { 'Game files found' } else { 'Game folder required' }
    $win.FindName('FolderPath').Text = $script:directory
    $win.FindName('OpenFolder').IsEnabled = [bool]$script:directory
}
function Select-GameDir {
    $dialog = New-Object System.Windows.Forms.FolderBrowserDialog
    $dialog.Description = 'Select the folder containing game_scarlett_master.exe'
    $dialog.ShowNewFolderButton = $false
    if ($script:directory) { $dialog.SelectedPath = $script:directory }
    try {
        if ($dialog.ShowDialog() -ne [Windows.Forms.DialogResult]::OK) { return }
        if (!(Test-Path -LiteralPath (Join-Path $dialog.SelectedPath 'game_scarlett_master.exe') -PathType Leaf)) {
            Set-Status 'This folder does not contain game_scarlett_master.exe.'
            return
        }
        Write-Text $gamePath ($dialog.SelectedPath + $nl)
        Refresh-Folder
        Set-Status 'Game folder saved'
    } finally { $dialog.Dispose() }
}

function Get-Fg($opts, $picture) {
    $xe = Get-Value $opts 'xess_fg' 'off'
    if ($xe -ne 'off') { return "xess:$xe" }
    $factor = Get-Value $picture 'frame_generation' 'off'
    if ($factor -eq 'off') { return 'off' }
    return ('{0}:{1}' -f (Get-Value $picture 'frame_generator'), $factor)
}
function Load-Settings {
    $opts = Read-LauncherOptions $optsPath
    $picture = Read-Text $picturePath
    $console = (Read-Text $consolePath).Trim()
    $script:loading = $true
    try {
        foreach ($key in $fields.Keys) {
            $value = switch ($key) {
                old_gpu { Get-Value $opts $key 'off' }
                rt_mode { Get-Value $opts $key 'auto' }
                console { if ($console -in 'x','s') { $console } else { 'x' } }
                fg { Get-Fg $opts $picture }
                frame_rate {
                    $override = Get-Value $opts $key
                    if ($override -ne 'default') { $override } else { Get-Value $picture $key }
                }
                default {
                    if ($fields[$key].File -eq 'options') { Get-Value $opts $key } else { Get-Value $picture $key }
                }
            }
            Set-Choice $key $value
            $original[$key] = $value
        }
    } finally { $script:loading = $false }
    Refresh-Folder
    Set-Status 'Saved settings loaded'
}
function Update-Fg($opts, $picture, $choice) {
    $parts = $choice.Split(':', 2)
    $xe = 'off'
    $factor = 'off'
    if ($parts[0] -eq 'xess') {
        $xe = $parts[1]
        if ((Get-Value $picture 'upscaler') -eq 'off') {
            $picture = Set-Value $picture 'upscaler' 'fsr' 'picture'
        }
    } elseif ($parts.Count -eq 2) {
        $factor = $parts[1]
        if ($parts[0] -eq 'fsr' -and $factor -in '3x','4x','6x','8x') {
            $opts = Set-Value $opts 'fg_proxy' 'off'
        }
        $picture = Set-Value $picture 'frame_generator' $parts[0] 'picture'
        if ((Get-Value $picture 'upscaler') -eq 'off') {
            $picture = Set-Value $picture 'upscaler' 'fsr' 'picture'
        }
    }
    $opts = Set-Value $opts 'xess_fg' $xe
    $picture = Set-Value $picture 'frame_generation' $factor 'picture'
    return @($opts, $picture)
}
function Save-Settings {
    if (!(Get-Process -Name larp -ErrorAction SilentlyContinue)) {
        $opts = Read-LauncherOptions $optsPath
        $picture = Read-Text $picturePath
        $oldOpts = $opts
        $oldPicture = $picture
        foreach ($key in $fields.Keys) {
            if ($key -in 'console','fg') { continue }
            $value = Get-Choice $key
            if ($original[$key] -eq $value) { continue }
            $field = $fields[$key]
            if ($field.File -eq 'options') { $opts = Set-Value $opts $key $value }
            else { $picture = Set-Value $picture $key $value $field.Section }
            if ($key -eq 'frame_rate') { $opts = Set-Value $opts 'frame_rate' 'default' }
        }
        if ($original['fg'] -ne (Get-Choice 'fg')) {
            $opts, $picture = Update-Fg $opts $picture (Get-Choice 'fg')
        }
        if ($picture -cne $oldPicture) { Write-Text $picturePath $picture }
        if ($opts -cne $oldOpts -or $oldOpts -cne (Read-Text $optsPath)) { Write-Text $optsPath $opts }
        if ($original['console'] -ne (Get-Choice 'console')) {
            Write-Text $consolePath ((Get-Choice 'console') + $nl)
        }
        Load-Settings
        Set-Status 'Saved · applies on next launch'
        return $true
    }
    Set-Status 'Close the game before saving settings'
    return $false
}
function Open-Path($path) {
    if ($path -and (Test-Path -LiteralPath $path)) { Start-Process -FilePath $path }
    else { Set-Status 'This path is not available yet' }
}
function Apply-Preset($scale, $fps) {
    Set-Choice 'resolution' '1920x1080'
    Set-Choice 'upscaler' 'fsr'
    Set-Choice 'upscaler_mode' $scale
    Set-Choice 'frame_rate' $fps
    Set-Status 'Preset selected · click Save or Play'
}

$toggle = [ordered]@{ default='Auto'; on='On'; off='Off' }
Add-Setting 'Picture' 'resolution' 'picture' 'picture' 'Resolution' '' ([ordered]@{ default='Auto'; '1920x1080'='1920 × 1080'; '2560x1440'='2560 × 1440'; '3440x1440'='3440 × 1440'; '3840x2160'='3840 × 2160'; '5120x1440'='5120 × 1440'; '1664x936'='1664 × 936'; '1280x720'='1280 × 720' })
Add-Setting 'Picture' 'upscaler' 'picture' 'picture' 'Upscaler' '' ([ordered]@{ default='Auto'; fsr='AMD FSR'; off='Game default' })
Add-Setting 'Picture' 'upscaler_mode' 'picture' 'picture' 'Upscaling mode' 'Quality and Balanced retain more fine detail.' ([ordered]@{ default='Auto'; native='Native'; 'ultra quality'='Ultra Quality'; quality='Quality'; balanced='Balanced'; performance='Performance'; 'ultra performance'='Ultra Performance' })
Add-Setting 'Picture' 'fg' 'virtual' '' 'Frame generation' 'Radeon supports up to 2× with XeSS. ZwynMFG uses FSR.' ([ordered]@{ 'off'='Off'; 'xess:2'='Intel XeSS 2×'; 'fsr:2x'='AMD FSR 2×'; 'fsr:3x'='ZwynMFG 3×'; 'fsr:4x'='ZwynMFG 4×'; 'fsr:6x'='ZwynMFG 6×'; 'fsr:8x'='ZwynMFG 8×' })
Add-Setting 'Picture' 'texture_detail' 'picture' 'picture' 'Texture detail' 'Lower this if video memory runs low.' ([ordered]@{ default='Auto'; full='Full'; '1 level down'='One level down'; '2 levels down'='Two levels down' })
Add-Setting 'Picture' 'borderless' 'picture' 'picture' 'Borderless window' '' $toggle
Add-Setting 'Picture' 'motion_blur' 'picture' 'picture' 'Motion blur' '' $toggle
Add-Setting 'Performance' 'old_gpu' 'options' '' 'Old GPUs' 'Experimental mesh emulation for GPUs without mesh shaders. Forces DXR off.' ([ordered]@{ off='Off (native mesh)'; on='On (compute + vertex)' })
Add-Setting 'Performance' 'rt_mode' 'options' '' 'Ray tracing (DXR)' 'On requests DXR when supported. Also available in F10. Restart to apply.' ([ordered]@{ auto='Auto'; on='On'; off='Off' })
Add-Setting 'Performance' 'console' 'virtual' '' 'Console profile' 'Series S can reduce load. Series X targets higher detail.' ([ordered]@{ x='Xbox Series X'; s='Xbox Series S' })
Add-Setting 'Performance' 'frame_rate' 'picture' 'picture' 'Frame-rate target' 'Base frame rate before frame generation.' ([ordered]@{ default='Auto'; '30'='30 FPS'; '40'='40 FPS'; '60'='60 FPS' })
Add-Setting 'Performance' 'compile_threads' 'options' '' 'Shader compilation threads' 'Fewer threads leave Windows more CPU time at startup.' ([ordered]@{ default='Auto'; '2'='2'; '4'='4'; '6'='6'; '8'='8'; max='All threads' })
Add-Setting 'Performance' 'pipeline_hold' 'options' '' 'Shader preparation on launch' 'A faster launch leaves some shaders to compile during play.' ([ordered]@{ all='All known shaders'; drawn='Previously drawn' })
Add-Setting 'Performance' 'antilag2' 'options' '' 'AMD Anti-Lag 2' 'Larp may pause Anti-Lag during frame generation.' ([ordered]@{ menu='Use F10 setting'; on='On'; off='Off' })
Add-Setting 'Controls' 'darner_mouse' 'options' '' 'Mouse controls' 'Press F6 to toggle mouse capture.' $toggle
Add-Setting 'Controls' 'prompts' 'options' '' 'Button prompts' '' ([ordered]@{ auto='Auto'; keys='Keyboard'; xbox='Xbox'; playstation='PlayStation' })

function Update-GpuOptions {
    $legacy = (Get-Choice 'old_gpu') -eq 'on'
    $rt = $fields['rt_mode'].Control
    $rt.IsEnabled = !$legacy
    $rt.Items[0].Content = if ($legacy) { 'Off (Old GPUs)' } else { 'Auto' }
    $rt.Items[1].Content = if ($legacy) { 'Off (Old GPUs)' } else { 'On' }
}
$fields['old_gpu'].Control.Add_SelectionChanged({ Update-GpuOptions })
Load-Settings
if ($SelfTest) {
    if ($fields.Count -ne 16) { throw 'Unexpected number of settings' }
    Set-Choice 'rt_mode' 'on'
    Set-Choice 'old_gpu' 'on'
    if ($fields['rt_mode'].Control.SelectedItem.Content -ne 'Off (Old GPUs)') { throw 'DXR override label failed' }
    if ($fields['rt_mode'].Control.IsEnabled) { throw 'Legacy override failed' }
    Set-Choice 'old_gpu' 'off'
    if (!$fields['rt_mode'].Control.IsEnabled) { throw 'Native override failed' }
    if ((Get-Choice 'rt_mode') -ne 'on' -or $fields['rt_mode'].Control.SelectedItem.Content -ne 'On') { throw 'DXR preference failed' }
    Set-Choice 'rt_mode' 'off'
    if ((Get-Choice 'rt_mode') -ne 'off') { throw 'DXR off failed' }
    Load-Settings
    $sample = '[picture]' + $nl + 'resolution = 1920x1080 ; keep' + $nl + '[controls]' + $nl
    $sample = Set-Value $sample 'resolution' '2560x1440' 'picture'
    $sample = Set-Value $sample 'upscaler' 'off' 'picture'
    $one, $two = Update-Fg '' $sample 'xess:2'
    if ((Get-Fg $one $two) -ne 'xess:2' -or (Get-Value $two 'upscaler') -ne 'fsr' -or !$two.Contains('2560x1440 ; keep')) { throw 'Config round-trip failed' }
    $one, $two = Update-Fg $one $two 'fsr:2x'
    if ((Get-Fg $one $two) -ne 'fsr:2x') { throw 'FG switch failed' }
    if ((Get-Fg 'xess_fg = off' 'frame_generation = off') -ne 'off') { throw 'Off mode failed' }
    if ($PreviewPath) {
    $one, $two = Update-Fg 'fg_proxy = on' $two 'fsr:4x'
    if ((Get-Fg $one $two) -ne 'fsr:4x' -or (Get-Value $one 'fg_proxy') -ne 'off') { throw 'ZwynMFG mode failed' }
    $scratch = Join-Path (Split-Path -Parent $PreviewPath) 'launcher-selftest.ini'
    Write-Text $scratch $one
    Write-Text $scratch $two
    if ((Read-Text $scratch) -cne $two) { throw 'Atomic save failed' }
    [IO.File]::Delete($scratch)

        $win.Show()
        $win.UpdateLayout()
        $width = [int]$win.ActualWidth
        $height = [int]$win.ActualHeight
        $bitmap = New-Object Windows.Media.Imaging.RenderTargetBitmap ($width, $height, 96, 96, [Windows.Media.PixelFormats]::Pbgra32)
        $bitmap.Render($win)
        $image = New-Object Windows.Media.Imaging.PngBitmapEncoder
        $image.Frames.Add([Windows.Media.Imaging.BitmapFrame]::Create($bitmap))
        $stream = [IO.File]::Create($PreviewPath)
        try { $image.Save($stream) } finally { $stream.Dispose(); $win.Close() }
    }
    Write-Output 'WPF layout and INI round-trip passed.'
    return
}
$win.FindName('PresetQuality').Add_Click({ Apply-Preset 'quality' '60' })
$win.FindName('PresetBalanced').Add_Click({ Apply-Preset 'balanced' '40' })
$win.FindName('PresetSpeed').Add_Click({ Apply-Preset 'balanced' '30' })
$win.FindName('PickFolder').Add_Click({ try { Select-GameDir } catch { Set-Status $_.Exception.Message } })
$win.FindName('OpenFolder').Add_Click({ Open-Path $script:directory })
$win.FindName('OpenLogs').Add_Click({ Open-Path (Join-Path $Root 'logs') })
$win.FindName('OpenBindings').Add_Click({ Open-Path (Join-Path $Root 'bindings.ini') })
$win.FindName('Reload').Add_Click({ try { Load-Settings } catch { Set-Status $_.Exception.Message } })
$win.FindName('Save').Add_Click({ try { Save-Settings | Out-Null } catch { Set-Status $_.Exception.Message } })
$win.FindName('Play').Add_Click({
    try {
        if (!$script:directory) { Select-GameDir }
        if (!$script:directory -or !(Save-Settings)) { return }
        if ((Read-Text $gamePath).Trim() -cne $script:directory) { Write-Text $gamePath ($script:directory + $nl) }
        $cmd = if ((Get-Choice 'console') -eq 's') { 'series-s.cmd' } else { 'series-x.cmd' }
        Start-Process -FilePath (Join-Path $Root $cmd) -WorkingDirectory $Root
        $win.Close()
    } catch { Set-Status $_.Exception.Message }
})
try {
    . (Join-Path $PSScriptRoot 'radeon-profile.ps1')
    $localData = [Environment]::GetFolderPath('LocalApplicationData')
    if ($env:ZWYN_ADRENALIN_PROFILE -ne 'off') { $profileStatus = Register-RadeonGame $Root (Join-Path $localData 'AMD\CN\gmdb.blb') }
    if ($profileStatus -eq 'Registered') { Set-Status 'Added to AMD Adrenalin - GTA VI (ZwynLarp)' }
    if ($profileStatus -eq 'Busy') { Set-Status 'Adrenalin profile will be retried on next launch' }
} catch { Write-Warning ('AMD profile registration: ' + $_.Exception.Message) }
[void]$win.ShowDialog()
