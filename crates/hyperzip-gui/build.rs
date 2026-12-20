//! Embeds the multi-resolution Windows `.ico` icon, version metadata, and
//! Windows 10/11 PerMonitorV2 High-DPI manifest directly into `hyperzip.exe`.

fn main() {
    println!("cargo:rerun-if-changed=../../assets/hyperzip.ico");
    println!("cargo:rerun-if-changed=../../assets/hyperzip.png");

    #[cfg(windows)]
    {
        let mut res = winresource::WindowsResource::new();
        res.set_icon("../../assets/hyperzip.ico");
        res.set("ProductName", "HyperZip V2.0");
        res.set("FileDescription", "HyperZip V2.0 - 极致性能多格式压缩与解压工具");
        res.set("CompanyName", "HyperZip Contributors");
        res.set("OriginalFilename", "HyperZip.exe");
        res.set("InternalName", "HyperZip");
        res.set_manifest(
            r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<assembly xmlns="urn:schemas-microsoft-com:asm.v1" manifestVersion="1.0" xmlns:asmv3="urn:schemas-microsoft-com:asm.v3">
  <assemblyIdentity version="2.0.0.0" processorArchitecture="*" name="HyperZip.Desktop" type="win32"/>
  <description>HyperZip V2.0 Native Archiver</description>
  <dependency>
    <dependentAssembly>
      <assemblyIdentity type="win32" name="Microsoft.Windows.Common-Controls" version="6.0.0.0" processorArchitecture="*" publicKeyToken="6595b64144ccf1df" language="*"/>
    </dependentAssembly>
  </dependency>
  <asmv3:application>
    <asmv3:windowsSettings>
      <dpiAware xmlns="http://schemas.microsoft.com/SMI/2005/WindowsSettings">true/pm</dpiAware>
      <dpiAwareness xmlns="http://schemas.microsoft.com/SMI/2016/WindowsSettings">PerMonitorV2</dpiAwareness>
    </asmv3:windowsSettings>
  </asmv3:application>
  <compatibility xmlns="urn:schemas-microsoft-com:compatibility.v1">
    <application>
      <supportedOS Id="{8e0f7a12-bfb3-4fe8-b9a5-48fd50a15a9a}"/>
    </application>
  </compatibility>
</assembly>
"#,
        );
        res.compile().expect("Failed to compile Windows icon/manifest resources");
    }
}
