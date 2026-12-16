use serde::Serialize;
use thiserror::Error;

#[derive(Debug, Error)]
pub enum AppError {
    #[error("文件读写失败: {0}")]
    Io(#[from] std::io::Error),

    #[error("数据库错误: {0}")]
    Db(#[from] rusqlite::Error),

    #[error("ZIP 压缩包错误: {0}")]
    Zip(#[from] zip::result::ZipError),

    #[error("7z 压缩包错误: {0}")]
    SevenZ(String),

    #[error("RAR 压缩包错误: {0}")]
    Rar(String),

    #[error("参数无效: {0}")]
    InvalidInput(String),

    #[error("未找到目标: {0}")]
    NotFound(String),

    #[error("{0}")]
    UnsupportedFormat(String),

    #[error("存在文件冲突: {0}")]
    Conflict(String),

    #[error("{0}")]
    Other(String),
}

#[derive(Serialize)]
struct SerializedError {
    code: &'static str,
    message: String,
}

impl AppError {
    pub fn code(&self) -> &'static str {
        match self {
            AppError::Io(_) => "IO_ERROR",
            AppError::Db(_) => "DB_ERROR",
            AppError::Zip(_) => "ZIP_ERROR",
            AppError::SevenZ(_) => "SEVENZ_ERROR",
            AppError::Rar(_) => "RAR_ERROR",
            AppError::InvalidInput(_) => "INVALID_INPUT",
            AppError::NotFound(_) => "NOT_FOUND",
            AppError::UnsupportedFormat(_) => "UNSUPPORTED_FORMAT",
            AppError::Conflict(_) => "CONFLICT",
            AppError::Other(_) => "OTHER",
        }
    }
}

impl Serialize for AppError {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        SerializedError {
            code: self.code(),
            message: self.to_string(),
        }
        .serialize(serializer)
    }
}
