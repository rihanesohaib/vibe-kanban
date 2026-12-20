use bytes::Bytes;
use futures::{Stream, StreamExt, TryStreamExt};
use tokio_util::{
    codec::{FramedRead, LinesCodec},
    io::StreamReader,
};

/// Extension trait for converting chunked string streams to line streams.
pub trait LinesStreamExt: Stream<Item = Result<String, std::io::Error>> + Sized {
    /// Convert a chunked string stream to a line stream.
    fn lines(self) -> futures::stream::BoxStream<'static, std::io::Result<String>>
    where
        Self: Send + 'static,
    {
        let reader = StreamReader::new(self.map(|result| result.map(Bytes::from)));
        FramedRead::new(reader, LinesCodec::new())
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))
            .boxed()
    }
}

impl<S> LinesStreamExt for S where S: Stream<Item = Result<String, std::io::Error>> {}

#[cfg(test)]
mod tests {
    use futures::{StreamExt, stream};

    use super::*;

    async fn collect(
        chunks: Vec<Result<String, std::io::Error>>,
    ) -> Vec<Result<String, std::io::Error>> {
        stream::iter(chunks).lines().collect().await
    }

    fn ok_lines(results: Vec<Result<String, std::io::Error>>) -> Vec<String> {
        results
            .into_iter()
            .map(|result| result.expect("line"))
            .collect()
    }

    #[tokio::test]
    async fn a_line_split_across_chunks_is_reassembled() {
        let lines = ok_lines(
            collect(vec![
                Ok("hel".into()),
                Ok("lo\nwor".into()),
                Ok("ld\n".into()),
            ])
            .await,
        );
        assert_eq!(lines, vec!["hello", "world"]);
    }

    #[tokio::test]
    async fn crlf_endings_drop_the_carriage_return() {
        let lines = ok_lines(collect(vec![Ok("one\r\ntwo\r\n".into())]).await);
        assert_eq!(lines, vec!["one", "two"]);
    }

    #[tokio::test]
    async fn a_trailing_line_without_a_newline_is_kept() {
        let lines = ok_lines(collect(vec![Ok("partial".into())]).await);
        assert_eq!(lines, vec!["partial"]);
    }

    #[tokio::test]
    async fn empty_chunks_and_blank_lines_stay_distinct() {
        let lines = ok_lines(
            collect(vec![
                Ok(String::new()),
                Ok("\n".into()),
                Ok("keep\n".into()),
                Ok(String::new()),
            ])
            .await,
        );
        assert_eq!(lines, vec!["", "keep"]);
    }

    #[tokio::test]
    async fn a_source_error_is_forwarded() {
        let results = collect(vec![
            Ok("before\n".into()),
            Err(std::io::Error::other("boom")),
        ])
        .await;
        assert_eq!(results[0].as_ref().unwrap(), "before");
        let err = results[1].as_ref().unwrap_err();
        assert_eq!(err.to_string(), "boom");
    }
}
